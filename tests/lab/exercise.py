#!/usr/bin/env python3
"""Functional test on four disposable QEMU guests. See tests/lab/README.md."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

ROUTER, PEER, A, B = (32122, 32222, 32322, 32422)
MAC_A, MAC_B = '02:54:00:22:01:03', '02:54:00:22:01:04'
DESTS = ('198.51.100.2', '[2001:db8:73::2]')
if len(sys.argv) != 2:
    sys.exit('usage: python3 tests/lab/exercise.py /path/to/disposable-lab-ssh-wrapper')
wrapper = Path(sys.argv[1]).resolve()


def run(port, cmd, *, stdin='', required=True):
    r = subprocess.run([str(wrapper), cmd], text=True, input=stdin, capture_output=True,
                       env=dict(os.environ, VM_PORT=str(port)), timeout=40)
    if required and r.returncode:
        raise RuntimeError((port, cmd, r.stderr))
    return r.stdout.strip()


def router(cmd):
    return run(ROUTER, cmd)


def api(method):
    return json.loads(router('ubus -t 30 call phoneproxy ' + method))


def submit(data, expected=True):
    # Pass only lab data, through stdin, to the executable registered in rpcd.
    msg = json.dumps({'config':json.dumps(data,ensure_ascii=False)}, ensure_ascii=False)
    reply = json.loads(run(ROUTER, '/usr/libexec/rpcd/phoneproxy call save', stdin=msg))
    assert reply['ok'] == expected, reply
    return reply


def apply(mode, node, *, devices=(MAC_A,), udp='block', dns='router', protect=True, **opts):
    c = dict(api('get')['config'], enabled=True, mode=mode, node=node,
             macs=list(devices), udp=udp, dns=dns, protect=protect, routing={"mode":"global"},egress={"strategy":"single"})
    result = submit({**c, **opts})
    assert result['status']['state'] == 'running' and result['status']['protected'] == protect
    return result['config']


def probe(client, tcp, udp):
    for ip in DESTS:
        result = run(client, '/tmp/peer tcp ' + ip + ':8080', required=False)
        if tcp == 'BLOCKED':
            assert result.startswith('ERROR'), (client, ip, result)
        else:
            want = 'DIRECT' if tcp == 'DIRECT' else tcp + ' ' + ip + ':8080'
            assert result == want, (client, ip, result, want)
        result = run(client, '/tmp/peer udp ' + ip + ':4242')
        assert result == udp, (client, ip, result, udp)


def direct(client):
    probe(client,'DIRECT','DIRECT-UDP')


def fingerprint():
    return router('sha256sum /etc/config/network /etc/config/firewall /etc/config/dhcp')


def eventually(condition, timeout=17):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if condition():
            return
        time.sleep(0.5)
    raise AssertionError(condition.__name__ + ' timed out')


def verify_activity():
    def observed():
        rows = api('activity')['entries']
        return {(r['mac'], r['protocol']) for r in rows if r['state'] == 'received'
                and r['download'] > 0 and r['upload'] > 0} == {
                    (m, p) for m in (MAC_A, MAC_B) for p in ('TCP', 'UDP')}
    eventually(observed)
    assert set(api('status')['perDevice']) == {MAC_A, MAC_B}
    for row in api('activity')['entries']:
        assert row['source'].endswith('03' if row['mac'] == MAC_A else '04')
        assert row['target'].endswith(':8080' if row['protocol']=='TCP' else ':4242')
        assert row['state'] != 'received' or row['download'] > 0
    assert api('clear')['ok'] and not api('activity')['entries']
    time.sleep(2.5)
    assert not api('activity')['entries']
    print('PASS  actual TCP and UDP return bytes attributed by device, clearing live records')


def verify_reconnect():
    config = api('get')['config']
    pid = router('cat /var/run/phoneproxy/pid')
    try:
        run(A, 'ifdown wan')
        router('echo 1 >/tmp/lab-phone-a-offline')
        eventually(lambda: '192.168.50.103/' not in run(A, 'ip addr show eth1'))
        assert not any(d['wifi'] and d['mac']==MAC_A for d in api('devices')['devices'])
        assert api('get')['config']['macs'] == [MAC_A]
        direct(B)
    finally:
        run(A, 'ifup wan')
        router('rm -f /tmp/lab-phone-a-offline')
    eventually(lambda: '192.168.50.103/' in run(A, 'ip addr show eth1') and
               'tentative' not in run(A, 'ip -6 addr show eth1') and
               '2001:db8:33::1 ' in run(A, 'ip -6 route show default'))
    assert any(d['wifi'] and d['mac']==MAC_A for d in api('devices')['devices'])
    probe(A, 'SOCKS5', 'SOCKS5-UDP')
    direct(B)
    assert api('get')['config'] == config and pid == router('cat /var/run/phoneproxy/pid')
    print('PASS  client link down/up with hostapd loss, preserved selection and core')
    # This only runs after verifying the disposable board, marker and lab MACs.
    router('set -e; nft delete table inet phoneproxy; nft delete table inet phoneproxy_lock; '
           'ip -4 rule del pref 10942; ip -6 route del local default dev lo table 163')
    def recovered():
        s = api('status')
        return s.get('lastRepair') and s['state']=='running' and s['protected'] and not s['error']
    eventually(recovered)
    probe(A, 'SOCKS5', 'SOCKS5-UDP')
    direct(B)
    assert api('get')['config'] == config and pid == router('cat /var/run/phoneproxy/pid')
    print('PASS  missing plugin tables, UDP route and policy rule recovered in place')


def via_host(client, host):
    # Test addresses remain on the mock link. Only the Host field changes.
    return run(client, "printf 'GET / HTTP/1.1\\r\\nHost: " + host +
               "\\r\\nConnection: close\\r\\n\\r\\n' | nc 198.51.100.2 8080 | tail -1", required=False)


def verify_routing(node):
    assert '223.5.5.5/32' in run(PEER, 'ip -4 addr show dev eth1')
    assert 'via 198.51.100.2' in router('ip route get 223.5.5.5')
    assert '192.168.50.243 www.baidu.com' in router('cat /tmp/hosts/lab-cndns')
    geo = api('get')['geo']
    assert geo['ready'] and 'cn' in geo['geosite'] and 'CN' in geo['geoip']
    base = apply('mihomo', node, udp='proxy', dns='proxy', routing={'mode':'rule'})
    assert base['routing']['cnDns'] and base['routing']['fallback']=='proxy'
    assert [r['kind'] for r in base['routing']['items']] == ['GEOSITE','GEOIP']
    assert via_host(A, 'www.baidu.com') == 'DIRECT'
    assert via_host(A, 'unlisted.example') == 'SOCKS5 198.51.100.2:8080'
    assert run(A, '/tmp/peer tcp 223.5.5.5:8080') == 'DIRECT'
    assert run(A, '/tmp/peer udp 223.5.5.5:4243') == 'DIRECT-UDP'
    assert run(A, '/tmp/peer udp 198.51.100.2:4242') == 'SOCKS5-UDP'
    assert '192.168.50.243' in run(A, 'nslookup -type=A www.baidu.com 192.168.50.1')
    def attributed():
        journal = api('activity')
        events = {(r['protocol'],r['route'],r['rule']) for r in journal['entries']
                  if r['mac']==MAC_A and r['state']=='received' and r['download']>0}
        return {('TCP','direct','GEOSITE,cn'),('TCP','direct','GEOIP,CN'),('TCP','proxy','MATCH'),
                ('UDP','direct','GEOIP,CN'),('UDP','proxy','MATCH')} <= events and all(journal['hits'][:3])
    eventually(attributed)
    direct(B)
    assert all(r['mac']==MAC_A for r in api('activity')['entries'])
    print('PASS  GeoSite and GeoIP, system DNS for cn, direct/proxy TCP and UDP decisions')
    route = base['routing']
    for invalid in [{'mode':'invalid'}, {'mode':'rule','items':[{'kind':'GEOIP','value':'cn,direct','action':'proxy'}]},
                    {'mode':'rule','items':route['items']*2}]:
        submit({**base,'node':None,'routing':invalid},False)
    assert api('get')['config'] == base
    rules = [{'kind':'DOMAIN-SUFFIX','value':'baidu.com','action':'proxy'},
             {'kind':'DOMAIN','value':'blocked.example','action':'reject'}] + route['items']
    def change(items,mode='rule',fallback='proxy'):
        current = api('get')['config']
        return submit({**current,'node':None,'routing':{'mode':mode,'items':items,'fallback':fallback}})['config']
    change(rules)
    assert via_host(A,'www.baidu.com').startswith('SOCKS5')
    assert via_host(A,'blocked.example') == ''
    assert via_host(B,'blocked.example') == 'DIRECT'
    def decisions():
        rows = api('activity')['entries']
        return any(r['rule']=='DOMAIN-SUFFIX,baidu.com' and r['route']=='proxy' for r in rows) and any(
            r['rule']=='DOMAIN,blocked.example' and r['state']=='rejected' for r in rows)
    eventually(decisions)
    change([route['items'][0], *rules[:2], route['items'][1]])
    assert via_host(A,'www.baidu.com')=='DIRECT'
    change([{**rules[1],'enabled':False}],fallback='direct')
    assert via_host(A,'blocked.example')=='DIRECT'
    current = change(rules,mode='global')
    assert len(current['routing']['items'])==4
    assert run(A,'/tmp/peer tcp 223.5.5.5:8080')=='SOCKS5 223.5.5.5:8080'
    assert via_host(A,'blocked.example').startswith('SOCKS5')
    direct(B)
    assert not router('test -e /var/run/phoneproxy/live/GeoSite.dat && echo unexpected || :')
    # An older LuCI tab that lacks the new field cannot silently reset it.
    legacy = {k:v for k,v in current.items() if k!='routing'}
    assert submit({**legacy,'node':None})['config']['routing']==current['routing']
    print('PASS  order, block, disable, default direct, global mode and legacy policy preservation')


def test():
    assert router('ubus call system board | jsonfilter -e "@.board_name"') == 'linux,dummy-virt'
    assert MAC_A.lower() in run(A,'cat /sys/class/net/eth1/address')
    assert MAC_B.lower() in run(B,'cat /sys/class/net/eth1/address')
    assert '198.51.100.2' in run(PEER,'ip -4 addr show eth1')
    assert 'Lab-WiFi' in router('ubus call hostapd.phoneproxy_lab get_clients')
    assert router('test -e /tmp/phoneproxy-disposable-lab && echo ok') == 'ok'
    rows = api('devices')['devices']
    assert {d['mac'] for d in rows if d['wifi']} == {MAC_A,MAC_B}
    before = fingerprint()
    api('disable')
    direct(A)
    direct(B)
    print('PASS  two independent dual-stack clients, plus Wi-Fi inventory')
    server = '198.51.100.2'
    auth = {'server':server,'username':'demo','password':'t@#st-中文'}
    c = apply('http', {**auth,'port':3129})
    assert c['node']['hasPassword'] and 'password' not in c['node']
    assert auth['password'] not in str(api('get'))
    probe(A,'HTTP','BLOCKED')
    direct(B)
    c = submit({**c,'keepPassword':True})['config']
    probe(A,'HTTP','BLOCKED')
    submit({**c,'keepPassword':True,'node':{**c['node'],'port':3128}},False)
    print('PASS  HTTP CONNECT, authentication, redaction and password reuse checks')
    for bad in [{'macs':[]}, {'macs':['ff:ff:ff:ff:ff:ff']}, {'macs':['invalid']},
                {'device':'wan'}, {'device':'br-lan '}, {'revision':-1},
                {'node':{'server':'proxy.test:80','port':3128}}, {'node':{'server':'x','port':65536}},
                {'mode':'http','udp':'proxy'}, {'udp':'direct','protect':True},
                {'mode':'mihomo','node':{'type':'direct','name':'X','server':'bad','port':1}},
                {'mode':'mihomo','node':{'type':'ss','name':'X','server':'bad','port':123}}]:
        submit({**c,**bad},False)
    assert api('get')['config'] == c
    probe(A,'HTTP','BLOCKED')
    print('PASS  input rejection, stale edits, no loss of the working node')
    apply('socks5', {**auth,'port':1081}, devices=(MAC_B,), udp='proxy', dns='proxy')
    direct(A)
    probe(B,'SOCKS5','SOCKS5-UDP')
    for server_ip in ['192.168.50.1','2001:db8:33::1']:
        for client in (A,B):
            assert '192.168.50.103' in run(client,'nslookup phone-a.lan ' + server_ip)
    assert api('status')['counts']['dns'] == 2
    count = int(run(PEER, 'grep -c "CONNECT 1.1.1.1:443" /tmp/fixture.log || true'))
    run(B, 'nslookup test.example 192.168.50.1', required=False)
    assert int(run(PEER, 'grep -c "CONNECT 1.1.1.1:443" /tmp/fixture.log')) > count
    print('PASS  switching target, authenticated SOCKS5 TCP/UDP and selective DNS redirect')
    node = {'name':'测试节点','type':'socks5','server':server,'port':1080}
    verify_routing(node)
    apply('mihomo', node, udp='proxy', devices=(MAC_A,MAC_B))
    probe(A,'SOCKS5','SOCKS5-UDP')
    probe(B,'SOCKS5','SOCKS5-UDP')
    verify_activity()
    apply('mihomo', None, udp='proxy')
    verify_reconnect()
    changed = False
    try:
        run(A,'ip addr del 192.168.50.103/24 dev eth1 && ip addr add 192.168.50.133/24 dev eth1 && ip route replace default via 192.168.50.1 dev eth1')
        changed = True
        assert 'SOCKS5' in run(A,'/tmp/peer tcp 198.51.100.2:8080')
        assert any(r['source']=='192.168.50.133' and r['mac']==MAC_A and r['download']>0
                   for r in api('activity')['entries'])
    finally:
        if changed:
            run(A,'ip addr del 192.168.50.133/24 dev eth1 && ip addr add 192.168.50.103/24 dev eth1 && ip route replace default via 192.168.50.1 dev eth1')
    router('fw4 reload')
    probe(A,'SOCKS5','SOCKS5-UDP')
    direct(B)
    print('PASS  imported node, multiple devices, IPv4 address change, firewall reload')
    for ipflag in ['-4','-6']:
        assert router('ip ' + ipflag + ' rule show').count('10942:') == 1
    router('kill "$(cat /var/run/phoneproxy/pid)"')
    time.sleep(0.3)
    assert api('status')['protected']
    probe(A,'BLOCKED','BLOCKED')
    direct(B)
    for _ in range(20):
        if api('status')['state'] == 'running':
            break
        time.sleep(0.5)
    probe(A,'SOCKS5','SOCKS5-UDP')
    print('PASS  fail-closed restart, unaffected second client and procd recovery')
    c = apply('socks5', {'server':server,'port':1080}, udp='direct', protect=False)
    probe(A,'SOCKS5','DIRECT-UDP')
    assert not router('ip -4 route show table 163')
    router('ip -4 route add 192.0.2.0/24 dev lo table 163')
    try:
        submit({**c,'udp':'proxy'},False)
        assert '192.0.2.0/24' in router('ip -4 route show table 163')
        assert api('get')['config'] == c
        probe(A,'SOCKS5','DIRECT-UDP')
    finally:
        router('ip -4 route del 192.0.2.0/24 dev lo table 163')
    print('PASS  opt-in UDP direct and rollback on existing policy route')
    api('disable')
    direct(A)
    direct(B)
    assert 'phoneproxy' not in router('nft list tables')
    assert '10942:' not in router('ip rule; ip -6 rule')
    assert 'mihomo' not in router('netstat -lnptu')
    assert fingerprint() == before
    print('PASS  cleanup, original firewall, DHCP and network files unchanged')


if __name__ == '__main__':
    test()
