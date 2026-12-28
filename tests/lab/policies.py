#!/usr/bin/env python3
"""1.7 regression cases for the two-client offline QEMU environment only."""
import json
import time
from outlets import GATEWAY as GW, PEER, MAC_A, MAC_B, A, B, rpc, run

BASE = 'http://192.88.99.1:11117/cgi-bin/lab'
SAMPLE = '''proxies:
 - {name: Pacific-01, type: socks5, server: 198.51.100.2, port: 1080, udp: true}
 - {name: North-02, type: http, server: 198.51.100.2, port: 3128}
 - {name: North-03, type: http, server: 198.51.100.2, port: 5103}
 - {name: North-Backup, type: http, server: 198.51.100.2, port: 5103}
 - {name: South-04, type: socks5, server: 198.51.100.2, port: 5104}
'''


def via(client, name):
    return run(client, "printf 'GET / HTTP/1.1\\r\\nHost: " + name +
               "\\r\\nConnection: close\\r\\n\\r\\n' | nc 198.51.100.2 8080 | tail -1")


def store(**kwargs):
    cfg = rpc('get')['config']
    for key in ('node', 'subscription', 'savedNodes', 'primaryId'):
        cfg.pop(key, None)
    return rpc('save', {'config': json.dumps(dict(cfg, **kwargs))})


def test():
    assert run(GW, 'test -f /tmp/phoneproxy-disposable-lab && echo ready') == 'ready'
    for port in [GW, PEER, A, B]:
        assert run(port, 'ubus call system board |jsonfilter -e "@.board_name"') == 'linux,dummy-virt'
    for client, mac in [(A, MAC_A), (B, MAC_B)]:
        assert run(client, 'cat /sys/class/net/eth1/address') == mac.lower()
    assert 'via 198.51.100.2' in run(GW, 'ip route get 192.88.99.1')
    assert '192.88.99.1/32' in run(PEER, 'ip addr show eth1')
    work = run(PEER, 'mktemp -d /tmp/pp-test.XXXXXX')
    assert work.startswith('/tmp/pp-test.') and work[13:].isalnum()
    publish = 'cat >' + work + '/test.yaml'
    run(PEER, publish, SAMPLE)
    run(PEER, f'mkdir {work}/cgi-bin;cat >{work}/cgi-bin/lab;chmod 755 {work}/cgi-bin/lab',
        '#!/bin/sh\necho "Content-type: text/plain"\n'
        'echo "Subscription-Userinfo: upload=10; download=20; total=1000000; expire=2000000000"\n'
        f'echo;cat {work}/test.yaml\necho hit >>{work}/calls\n')
    pid = run(PEER, f'uhttpd -f -h {work} -p 192.88.99.1:11117 </dev/null >/dev/null 2>&1 & echo $!')
    assert pid.isdigit() and int(pid)>1
    try:
        time.sleep(.4)
        feed = rpc('subscribe', dict(url=BASE, allowHttp=True))
        source = feed['source']['id']

        def nodes():
            return rpc('nodes', dict(id=source))

        def manage(op, label='', expected=True, **extra):
            return rpc('manage', dict(id=source, op=op, label=label,
                                      token=nodes()['token'], **extra), expected)

        if feed['removed']:
            manage('restore')
        feed = nodes()
        assert feed['source']['quota']['download'] == 20
        assert feed['source']['hours'] == 0
        manage('schedule', expected=False, hours=6)
        manage('schedule', hours=6, allowHttp=True)
        assert nodes()['source']['hours'] == 6
        manage('schedule', hours=0)
        assert nodes()['source']['hours'] == 0
        print('PASS  quota, scheduling disabled by default, separate HTTP consent')
        ids = [n['id'] for n in feed['nodes']]
        if not feed['nodes'][3]['favorite']:
            manage('favorite', ids[3])
        copies = manage('duplicates')['ids']
        assert ids[2] in copies and ids[3] not in copies
        manage('dedup', '[]', False)
        manage('dedup', json.dumps(copies))
        assert nodes()['removed'] == len(copies)
        manage('recover', ids[2])
        if nodes()['removed']:
            manage('restore')
        assert [n['id'] for n in nodes()['nodes']] == ids
        print('PASS  duplicate review, protect favorite, selective and full restore')
        same = nodes()['token']
        run(PEER, publish, SAMPLE.replace('5104', '5105'))
        preview = rpc('subscribe', dict(id=source, preview=True, allowHttp=True))
        assert preview['preview'] and preview['delta']['changed'] == 1
        assert 'cgi-bin' not in json.dumps(preview)
        assert nodes()['token'] == same
        manage('cancel', preview['candidate'])
        manage('commit', preview['candidate'], False)
        preview = rpc('subscribe', dict(id=source, preview=True, allowHttp=True))
        hits = run(PEER, f'wc -l <{work}/calls')
        manage('commit', preview['candidate'])
        assert run(PEER, f'wc -l <{work}/calls') == hits
        feed = nodes()
        assert feed['nodes'][3]['favorite'] and feed['nodes'][4]['id'] != ids[4]
        print('PASS  one fetch per preview, cancellation, changed credentials never reassigned')
        private = {MAC_A:dict(alias='工作手机', dns='proxy', udp='proxy', routing=dict(mode='rule',items=[
            dict(kind='GEOSITE', value='youtube', action='direct'),
            dict(kind='GEOIP', value='CN', action='direct')])), MAC_B:dict(alias='平板')}
        store(mode='subscription', enabled=True, protect=True, udp='block', dns='router',
              macs=[MAC_A,MAC_B], routing={'mode':'global'},profiles=private,
              selection=dict(token=feed['token'], index=0), egress={'strategy':'single'})
        assert via(A,'www.youtube.com') == 'DIRECT'
        assert via(B,'www.youtube.com').startswith('SOCKS5 ')
        assert via(A,'other.example').startswith('SOCKS5 ')
        assert run(A,'/tmp/peer udp 198.51.100.2:4242') == 'SOCKS5-UDP'
        assert run(A,'/tmp/peer udp 223.5.5.5:4243') == 'DIRECT-UDP'
        assert run(B,'/tmp/peer udp 198.51.100.2:4242') == 'BLOCKED'
        for client in [A, B]:
            assert '192.168.50.103' in run(client,'nslookup phone-a.lan 192.168.50.1')
        counts = rpc('status')['perDevice']
        assert counts[MAC_A]['dns']>0 and counts[MAC_B]['dns']==0
        for key,expected in [(MAC_A,'direct'),(MAC_B,'proxy')]:
            q = dict(target='www.youtube.com', port=443, network='TCP', mac=key)
            assert rpc('match',q)['action'] == expected
        print('PASS  per-MAC GeoSite, GeoIP, UDP, DNS and offline preview agree with live data')
        time.sleep(2.5)
        events = rpc('activity')['entries']
        assert any(e['mac']==MAC_A and e['rule']=='GEOSITE,youtube' and e['route']=='direct' for e in events)
        assert any(e['mac']==MAC_A and e['rule']=='GEOIP,CN' and e['protocol']=='UDP' for e in events)
        report = rpc('diagnose',dict(mac=MAC_A))
        assert not report['active']
        assert any(x.get('counts',{}).get('proxy') for x in report['items'])
        assert '198.51.' not in json.dumps(report)
        rpc('diagnose', dict(mac='02:11:11:11:11:11'), False)
        print('PASS  independent TCP/UDP attribution, real reply evidence and diagnosis scope')
        private[MAC_A]['paused']=True
        store(profiles=private)
        assert via(A,'other.example')=='DIRECT'
        assert via(B,'other.example').startswith('SOCKS5 ')
        assert rpc('diagnose',dict(mac=MAC_A,active=True))['active'] is False
        private[MAC_B]['paused']=True
        store(profiles=private)
        assert via(B,'other.example')=='DIRECT' and rpc('status')['state']=='running'
        assert 'pp_tcp_' not in run(GW,'nft list table inet phoneproxy')
        print('PASS  pause one or all with no catch-all and no interruption to unselected devices')
        for key in [MAC_A, MAC_B]:
            private[key]['paused']=False
        spec=dict(source=source, include='North', limit=1, sort='source')
        query=dict(strategy='single',filter=json.dumps(spec))
        picked=rpc('candidates',query)
        assert picked['matched']==2 and picked['members'][0]['id']==ids[1]
        group = dict(id='group-'+'b'*24,name='自动候选',strategy='single',members=[ids[1]],dynamic=spec,interval=120)
        store(profiles=private, egress=dict(groups=[group], assignments={MAC_B:group['id']}))
        assert via(B,'other.example').startswith('HTTP ')
        pid_before=run(GW,'cat /var/run/phoneproxy/pid')
        run(PEER, publish, SAMPLE.replace('North-', 'West-'))
        rpc('subscribe', dict(id=source,allowHttp=True))
        assert rpc('sync')['held']==[group['id']]
        assert via(B,'other.example').startswith('HTTP ')
        run(PEER, publish, SAMPLE.replace('Pacific-', 'North-Pacific-'))
        rpc('subscribe', dict(id=source,allowHttp=True))
        assert rpc('sync')['changed']==1
        assert pid_before==run(GW,'cat /var/run/phoneproxy/pid')
        assert via(B,'other.example').startswith('SOCKS5 ')
        assert rpc('get')['config']['primaryId']==ids[0]
        print('PASS  shortage preserves active snapshot, recovery hot-reloads group and retains primary')
        run(PEER, publish, SAMPLE)
        feed=rpc('subscribe',dict(id=source,allowHttp=True))
        store(egress={'strategy':'single'}, profiles={}, selection=dict(token=feed['token'],index=0),
              routing={'mode':'rule'},udp='block',dns='proxy')
        assert rpc('get')['config']['profiles']=={}
    finally:
        run(PEER, f'kill {pid}; rm -f {work}/test.yaml {work}/cgi-bin/lab {work}/calls; rmdir {work}/cgi-bin {work}')


if __name__=='__main__':
    test()
