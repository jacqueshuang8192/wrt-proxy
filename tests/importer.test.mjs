import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { readFileSync } from 'node:fs';
import { parseNodes, normalizeMAC, parseURL } from '../src/importer.mjs';

const sample = [
  'mode: global',
  'tun: {enable: true}',
  'external-controller: 0.0.0.0:9000',
  'defaults: &d { type: socks5, server: 192.0.2.1, port: "1080", udp: true }',
  'proxies:',
  '  - { <<: *d, name: 手机节点, password: "00123" }',
  '  - { name: 第二个, type: http, server: example.test, port: 3128 }',
  'rules: [MATCH,DIRECT]'
].join('\n');

test('Mihomo imports outbound nodes, preserves anchors and discards global config', () => {
  const nodes = parseNodes(sample);
  assert.equal(nodes.length, 2);
  assert.deepEqual(nodes[0], { type:'socks5', server:'192.0.2.1', port:1080, udp:true, name:'手机节点', password:'00123' });
  assert.equal(nodes[1].type, 'http');
  for (const k of ['tun', 'rules', 'external-controller', 'mode']) assert.equal(k in nodes[0], false);
});

test('accepts a single node, a node array, and an inline proxy provider', () => {
  const node = { name:'direct test', type:'http', server:'2001:db8::1', port:8080 };
  for (const conf of [node,[node],{'proxy-providers':{demo: { type:'inline', payload:[node] }}}])
    assert.deepEqual(parseNodes(JSON.stringify(conf)), [node]);
});

test('rejected input never includes the text of a secret in the error', () => {
  for (const invalid of [
    '', 'proxies: [broken:SECRET', 'proxies: []', 'proxies: [1,2,3]',
    'proxy-providers: {remote: {type: http, url: "https://test.invalid/SECRET"}}',
    'proxies: [{ name: a, type: http, port: 65536, server: t.test }]',
    'proxies: []\nproxies: []', 'x'.repeat(2097153)
  ]) assert.throws(() => parseNodes(invalid), e => !e.message.includes('SECRET'));
});

test('manual MAC entry rejects multicast, zero, wildcard and partial addresses', () => {
  for (const good of ['02:aa:bb:cc:dd:ee','02-AA-BB-CC-DD-EE','02aabbccddee'])
    assert.equal(normalizeMAC(good), '02:AA:BB:CC:DD:EE');
  for (const bad of ['01:00:00:00:00:00', 'FF:FF:FF:FF:FF:FF','00:00:00:00:00:00','all','','02:00:00:00:00:0*'])
    assert.throws(() => normalizeMAC(bad));
});

test('SOCKS5 and HTTP URLs handle credentials, IPv6 and default ports', () => {
  assert.deepEqual(parseURL('socks5://demo:p%40ss%23word@[2001:db8::1]:1081'), {
    type:'socks5',server:'2001:db8::1',port:1081,username:'demo',password:'p@ss#word',tls:false
  });
  assert.equal(parseURL('http://test.invalid').port, 80);
  assert.equal(parseURL('https://test.invalid:80/').port, 80);
  assert.equal(parseURL('https://test.invalid/').tls, true);
  assert.equal(parseURL('socks5://test.invalid').port, 1080);
  for (const bad of ['ftp://test.invalid','http://test.invalid:0','https://test.invalid/sub?token=abc','http://:1080'])
    assert.throws(() => parseURL(bad));
});

test('packaged browser module and LuCI view compile and parse the same inputs', () => {
  const dir = new URL('../root/www/luci-static/resources/',import.meta.url);
  const code = readFileSync(new URL('phoneproxy/importer.js',dir),'utf8');
  const bundled = Function('baseclass',code)({extend:x=>x});
  assert.deepEqual(bundled.parseNodes(sample), parseNodes(sample));
  assert.equal(bundled.normalizeMAC('02aabbccddee'), '02:AA:BB:CC:DD:EE');
  assert.doesNotThrow(()=> Function(readFileSync(new URL('view/phoneproxy.js',dir),'utf8')));
});

test('plugin ACL is limited to the public RPC methods', () => {
  const acl = JSON.parse(readFileSync(new URL('../root/usr/share/rpcd/acl.d/luci-app-phoneproxy.json',import.meta.url)));
  assert.deepEqual(acl['luci-app-phoneproxy'].read, {ubus:{phoneproxy:['get','devices','status']}});
  assert.deepEqual(acl['luci-app-phoneproxy'].write, {ubus:{phoneproxy:['save','disable']}});
});
