import * as fs from 'fs';
import { rules } from './rules.uc';

export const DIR = '/var/run/phoneproxy';
export const CONFIG = '/etc/phoneproxy/config.json';

export function writePrivate(path, data) {
	let file = fs.open(path + '.new', 'w', 0600);
	let written = file?.write(data);
	if (!file?.close() || written != length(data) || !fs.rename(path + '.new', path)) {
		fs.unlink(path + '.new');
		die('写入配置失败，请检查剩余空间。');
	}
};

export function readConfig() {
	if (!fs.stat(CONFIG)) return {
		enabled: false, device: 'br-lan', macs: [], mode: 'mihomo',
		udp: 'block', dns: 'router', protect: false, revision: 0
	};
	try {
		let c = json(fs.readfile(CONFIG));
		if (type(c) == 'object') return c;
	} catch (e) {}
	die('无法读取已保存的设置，请恢复 /etc/phoneproxy/config.json。');
};

export function isMAC(s) {
	return type(s) == 'string' && match(s, /^[0-9A-F][02468ACE](:[0-9A-F]{2}){5}$/) && s != '00:00:00:00:00:00';
};

function checkString(v, limit) {
	return type(v) == 'string' && length(v) <= limit && !match(v, /[[:cntrl:]]/);
}

function checkNode(node, mode, udp) {
	if (type(node) != 'object' || length(sprintf('%J', node)) > 24576)
		die('请填写代理或选择一个 Mihomo 节点。');
	if (!checkString(node.server, 253) || !match(node.server, /^[a-zA-Z0-9_.:-]+$/) ||
	    !match(node.server, /[a-zA-Z0-9]/))
		die('代理服务器应为主机名或 IP 地址，不含协议和端口。');
	if ((index(node.server, ':') >= 0 || match(node.server, /^[0-9.]+$/)) && !iptoarr(node.server))
		die('IP 地址不完整。请将端口填在独立的端口栏中。');
	if (index(node.server, ':') < 0) {
		let host = replace(node.server, /\.$/, '');
		for (let label in split(host, '.'))
			if (!match(label, /^[A-Za-z0-9_]([A-Za-z0-9_-]{0,61}[A-Za-z0-9_])?$/))
				die('请检查代理服务器域名。');
	}
	if (type(node.port) != 'int' || node.port < 1 || node.port > 65535)
		die('代理端口范围是 1 到 65535。');
	if (mode == 'mihomo') {
		if (!checkString(node.name, 240) || !length(trim(node.name)))
			die('节点缺少有效名称。');
		if (index(['ss','ssr','vmess','vless','trojan','socks5','http','snell','hysteria',
		           'hysteria2','tuic','wireguard','anytls','mieru','ssh','sudoku','naive'], node.type) < 0)
			die('该节点类型不支持独立代理。请使用带 server 和 port 的普通出站节点。');
		for (let k in ['dialer-proxy','interface-name','routing-mark','private-key-path',
		               'certificate','ca','ca-str','client-cert','client-key','iptables','listeners','tun']) {
			if (k in node) die('请移除链式代理、路由覆盖或外部证书文件设置后再导入。');
		}
	} else {
		// A manual proxy can only set these fields. Never accept inbound
		// settings, arbitrary file names or commands from a form.
		let clean = { name: mode == 'http' ? 'HTTP' : 'SOCKS5', type: mode,
			server: node.server, port: node.port };
		if (length(node.username) || length(node.password)) {
			if (!checkString(node.username, 255) || !length(node.username) ||
			    !checkString(node.password ?? '', 1024))
				die('请检查用户名和密码。使用密码时必须同时填写用户名。');
			clean.username = node.username;
			clean.password = node.password ?? '';
		}
		if (node.tls === true) clean.tls = true;
		if (mode == 'socks5') clean.udp = udp == 'proxy';
		node = clean;
	}
	if (udp == 'proxy' && (node.type == 'http' || node.type == 'ssh' || node.udp === false))
		die('该节点不支持 UDP 转发，请选择阻止或直连 UDP。');
	return node;
}

export function validate(input, old) {
	if (type(input) != 'object' || type(input.enabled) != 'bool') die('设置格式不正确。');
	let c = {
		enabled: input.enabled, device: input.device, macs: [],
		mode: input.mode, udp: input.udp, dns: input.dns, protect: input.protect === true,
		revision: (old?.revision ?? 0) + 1
	};
	if (!checkString(c.device, 15) || !match(c.device, /^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$/) ||
	    c.device == 'lo' || match(c.device, /^(wan|pppoe-wan)[0-9]*$/))
		die('请选择手机接入的 LAN 设备，例如 br-lan。');
	if (type(input.macs) != 'array' || length(input.macs) > 32)
		die('设备列表不正确，最多可选择 32 台。');
	for (let m in input.macs) {
		if (type(m) != 'string' || !isMAC(uc(m))) die('请填写有效的单播 MAC 地址。');
		if (index(c.macs, uc(m)) < 0) push(c.macs, uc(m));
	}
	if (c.enabled && !length(c.macs)) die('至少选择一台设备后才能启用。');
	if (index(['block','direct','proxy'], c.udp) < 0 ||
	    index(['router','proxy'], c.dns) < 0 ||
	    index(['socks5','http','mihomo'], c.mode) < 0) die('未知的代理选项。');
	if (c.protect && c.udp == 'direct') die('启用断线保护时不能允许 UDP 直连。');
	let node = input.node;
	if (!node && c.mode == old?.mode) node = old.node;
	if (input.keepPassword === true) {
		if (c.mode == 'mihomo' || old?.mode != c.mode || node?.server != old?.node?.server ||
		    node?.port != old?.node?.port || node?.username != old?.node?.username ||
		    !!node?.tls != !!old?.node?.tls || !length(old?.node?.password))
			die('目标或账号有变更，请重新输入密码。');
		node.password = old.node.password;
	}
	if (c.enabled || node) c.node = checkNode(node, c.mode, c.udp);
	return c;
};

export function publicConfig(c) {
	let result = { ...c };
	if (c.node) {
		result.node = { name: c.node.name, type: c.node.type };
		if (c.mode == 'mihomo' && c.node.udp === false) result.node.udp = false;
		if (c.mode != 'mihomo') {
			result.node.server = c.node.server;
			result.node.port = c.node.port;
			result.node.username = c.node.username ?? '';
			result.node.hasPassword = !!length(c.node.password);
			result.node.tls = !!c.node.tls;
		}
	}
	return result;
};

export function renderFiles(c, dir) {
	const outbound = { ...c.node, name: 'PhoneProxy' };
	let conf = {
		'redir-port': 17941, 'allow-lan': true, 'bind-address': '*',
		'log-level': 'error', 'find-process-mode': 'off',
		'ipv6': true, 'mode': 'rule', 'profile': { 'store-selected': false },
		'proxies': [outbound], 'rules': ['MATCH,PhoneProxy', 'MATCH,REJECT']
	};
	if (c.udp == 'proxy') {
		conf['tproxy-port'] = 17942;
		if (outbound.udp == null) outbound.udp = true;
	}
	if (c.dns == 'proxy') conf.dns = {
		'enable': true, 'listen': ':17953', 'ipv6': true,
		'enhanced-mode': 'redir-host', 'respect-rules': true,
		'proxy-server-nameserver': ['system'],
		'nameserver': ['https://1.1.1.1/dns-query'],
		'nameserver-policy': { '+.lan': 'system', '+.home.arpa': 'system', '+.local': 'system' }
	};
	writePrivate(dir + '/config.yaml', sprintf('%J\n', conf));
	writePrivate(dir + '/guard.nft', rules(c, true));
	writePrivate(dir + '/active.nft', rules(c, false));
	writePrivate(dir + '/interface', c.device + '\n');
	writePrivate(dir + '/options', c.udp + ' ' + c.dns + '\n');
};
