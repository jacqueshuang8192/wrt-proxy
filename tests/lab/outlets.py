#!/usr/bin/env python3
"""Subscription, hot reload and per-MAC routing on the isolated four-VM lab."""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import time

if len(sys.argv) != 2 or not __debug__:
    sys.exit('usage: python3 tests/lab/outlets.py /path/to/disposable-lab-ssh-wrapper')

wrapper = Path(sys.argv[1]).resolve()
GATEWAY, PEER, A, B = 32122, 32222, 32322, 32422
MAC_A, MAC_B = '02:54:00:22:01:03', '02:54:00:22:01:04'
BASE = 'http://192.88.99.1:11119/test.yaml'
SAMPLE = '''proxies:
  - {name: Lab-HTTP, type: http, server: 198.51.100.2, port: 3128}
  - {name: Lab-SOCKS, type: socks5, server: 198.51.100.2, port: 1080, udp: true}
'''


def run(port, command, data=''):
    r = subprocess.run([str(wrapper), command], text=True, input=data, capture_output=True,
                       env=dict(os.environ, VM_PORT=str(port)), check=True, timeout=45)
    return r.stdout.strip()


def rpc(method, data=None, success=True):
    r = json.loads(run(GATEWAY, 'ubus -t 40 call phoneproxy ' + method + ' ' +
                       shlex.quote(json.dumps(data or {}))))
    assert r.get('ok',True) == success, (method, r.get('error'))
    return r


def test():
    assert run(GATEWAY, 'test -f /tmp/phoneproxy-disposable-lab && echo ready') == 'ready'
    for port in [GATEWAY, PEER, A, B]:
        assert run(port, 'ubus call system board |jsonfilter -e "@.board_name"') == 'linux,dummy-virt'
    assert MAC_A.lower() == run(A, 'cat /sys/class/net/eth1/address')
    assert MAC_B.lower() == run(B, 'cat /sys/class/net/eth1/address')
    assert '192.88.99.1/32' in run(PEER, 'ip addr show eth1')
    assert 'via 198.51.100.2' in run(GATEWAY, 'ip route get 192.88.99.1')
    run(GATEWAY, 'command -v curl')
    work = run(PEER, 'mktemp -d /tmp/pp-test.XXXXXX')
    assert work.startswith('/tmp/pp-test.') and work[13:].isalnum()
    publish = 'cat >' + work + '/test.yaml'
    run(PEER, publish, SAMPLE)
    pid = run(PEER, f'uhttpd -f -h {work} -p 192.88.99.1:11119 </dev/null >/dev/null 2>&1 & echo $!')
    assert pid.isdigit() and int(pid)>1
    try:
        time.sleep(.4)
        before = rpc('get')['config']
        rpc('subscribe',{'url':BASE},False)
        feed = rpc('subscribe',{'url':BASE,'allowHttp':True})
        source = feed['source']['id']
        assert len(feed['nodes']) == 2 and 'test.yaml' not in json.dumps(feed)
        assert rpc('get')['config'] == before
        run(PEER,publish,'proxies: []')
        rpc('subscribe',{'id':source,'allowHttp':True},False)
        assert rpc('nodes',{'id':source})['token'] == feed['token']
        print('PASS  saved feed, HTTP consent, failed refresh preserves the list')
        def apply(assigned):
            config = rpc('get')['config']
            for key in ['node','subscription','savedNodes','primaryId']:
                config.pop(key,None)
            config.update(mode='subscription',enabled=True,udp='block',dns='router',protect=True,
                          macs=[MAC_A,MAC_B],routing={'mode':'rule'},selection={'token':feed['token'],'index':0},
                          egress={'strategy':'single','assignments':assigned})
            return rpc('save',{'config':json.dumps(config)})
        apply({MAC_B:feed['nodes'][1]['id']})
        cmd = '/tmp/peer tcp 198.51.100.2:8080'
        assert run(A,cmd).startswith('HTTP ')
        assert run(B,cmd).startswith('SOCKS5 ')
        time.sleep(.3)
        nodes = {row['mac']:row['node'] for row in rpc('activity')['entries'] if row['download']}
        assert nodes[MAC_A]=='Lab-HTTP' and nodes[MAC_B]=='Lab-SOCKS'
        print('PASS  same destination, different confirmed device exits')
        core = run(GATEWAY,'cat /var/run/phoneproxy/pid')
        assert apply({MAC_B:feed['nodes'][0]['id']})['applied']=='hot'
        assert run(B,cmd).startswith('HTTP ')
        assert core==run(GATEWAY,'cat /var/run/phoneproxy/pid')
        rpc('disable')
        assert rpc('nodes',{'id':source})['token']==feed['token']
        print('PASS  live reassignment with stable core PID, saved nodes available after stop')
    finally:
        run(PEER,f'kill {pid}; rm -f {work}/test.yaml; rmdir {work}')


if __name__=='__main__':
    test()
