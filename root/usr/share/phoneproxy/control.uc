import * as fs from 'fs';
import { DIR, CONFIG, writePrivate, readConfig, validate, publicConfig, renderFiles } from './config.uc';
import { protectionRules } from './rules.uc';
import { devices } from './devices.uc';

const engine = '/usr/share/phoneproxy/engine';
const init = '/etc/init.d/phoneproxy';
const errors = {
	'10': '生成运行配置失败，请检查存储空间和已选设备。',
	'11': '找不到可用的 Mihomo 内核，或解压空间不足。请先安装匹配的内核。',
	'12': '缺少 nft 命令，请检查 firewall4。',
	'13': 'Mihomo 校验未通过。请检查节点参数和内核版本或架构。',
	'14': '系统不支持所需的 nftables 规则，请检查 nft-nat、nft-fib 和 firewall4。',
	'15': '当前固件无法使用 UDP TProxy。请使用匹配本机内核的 kmod-nft-tproxy，或改为阻止 UDP。',
	'16': '同名防火墙表已存在，未覆盖现有规则。',
	'17': '监听端口已被占用。请检查 17941、17942 和 17953。',
	'18': '无法创建 UDP 策略路由，请检查路由表 163 和优先级 10942 是否冲突。',
	'19': 'Mihomo 未能绑定所有监听端口，请检查内核、内存和端口。',
	'20': 'Mihomo 已退出，等待服务恢复。',
	'21': '内存盘无法容纳 60.2 MiB 的 Mihomo 内核。请释放空间或改用已有的内核文件。',
	'22': '断线保护规则未能加载，请检查同名的 phoneproxy_lock 表和 nftables。'
};
function read(cmd) {
	let f = fs.popen(cmd + ' 2>/dev/null');
	if (!f) return '';
	let out = f.read('all');
	f.close();
	return trim(out ?? '');
}
function runtime() {
	let s = trim(fs.readfile(DIR + '/state') ?? 'stopped');
	const pid = trim(fs.readfile(DIR + '/pid') ?? '');
	const alive = match(pid, /^[0-9]+$/) && fs.stat('/proc/' + pid) != null;
	let counts = { tcp: 0, udp: 0, block: 0, dns: 0 };
	if (s == 'running') {
		let rules = read('nft list table inet phoneproxy');
		if (!alive || index(rules, 'pp_tcp') < 0) s = 'lost';
		for (let line in split(rules, '\n')) {
			let m = match(line, /counter packets ([0-9]+).*comment "pp_(tcp|udp|block|dns)"/);
			if (m) counts[m[2]] = int(m[1]);
		}
	}
	const wantLock = !!fs.stat(DIR + '/owns_lock');
	const hasLock = wantLock && system('nft list table inet phoneproxy_lock >/dev/null 2>&1') == 0;
	if (s == 'running' && wantLock && !hasLock) s = 'lost';
	return {
		state: s, core: read(engine + ' core'), counts, protected: hasLock,
		error: errors[s] ?? (s == 'lost' ? '内核或规则已丢失，请重新应用。' : ''),
		tproxy: !!(fs.stat('/sys/module/nft_tproxy') || length(fs.glob('/lib/modules/*/nft_tproxy.ko*')))
	};
}
function storeConfig(c) {
	fs.mkdir('/etc/phoneproxy', 0700);
	writePrivate(CONFIG, sprintf('%J\n', c));
}
function start(c) {
	if (!c.enabled) {
		if (system(init + ' stop >/dev/null 2>&1') != 0) return '无法停止服务。';
		return null;
	}
	if (system(init + ' enable >/dev/null 2>&1') != 0 ||
	    system(init + ' restart >/dev/null 2>&1') != 0) return '无法启动 procd 服务。';
	for (let i = 0; i < 95; i++) {
		sleep(100);
		let s = trim(fs.readfile(DIR + '/state') ?? '');
		if (s == 'running') return null;
		if (errors[s]) return errors[s];
	}
	return '等待 Mihomo 启动超时。';
}
function save(old, c) {
	if (c.enabled) {
		if (!fs.stat('/sys/class/net/' + c.device)) die('所选入站设备不存在，请刷新列表。');
		fs.mkdir(DIR + '/check', 0700);
		if (c.protect) {
			writePrivate(DIR + '/check/block.nft', protectionRules(c));
			if (system('nft -c -f /var/run/phoneproxy/check/block.nft >/dev/null 2>&1') != 0)
				die(errors['22']);
		}
		renderFiles(c, DIR + '/check');
		let result = system(engine + ' check >/dev/null 2>&1', 14000);
		fs.unlink(DIR + '/check/config.yaml');
		if (result != 0) {
			if (!old.enabled) fs.unlink(DIR + '/mihomo');
			die(errors[result] ?? '校验超时或执行失败，请检查内存。');
		}
	}
	storeConfig(c);
	let err = start(c);
	if (err) {
		storeConfig(old);
		let rollback = start(old);
		die(err + (rollback ? ' 恢复原设置失败，请检查服务状态。' : ' 已恢复原设置。'));
	}
	return { ok: true, config: publicConfig(c), status: runtime() };
}
function handle(method) {
	if (method == 'status') return runtime();
	if (method == 'devices') return devices();
	let old = readConfig();
	if (method == 'get') return { config: publicConfig(old), status: runtime() };
	if (method == 'disable')
		return save(old, { ...old, enabled: false, revision: old.revision + 1 });
	if (method == 'save') {
		let data;
		try {
			let req = json(fs.stdin.read('all'));
			if (type(req.config) == 'string' && length(req.config) <= 32768) data = json(req.config);
		} catch (e) {}
		if (type(data) != 'object') die('配置不是有效的 JSON 或超过 32 KiB。');
		if (old.revision !== data.revision) die('设置已更新，请刷新页面后再保存。');
		return save(old, validate(data, old));
	}
	die('未知操作。');
}
try {
	if (ARGV[0] == 'protection') {
		let c = validate(readConfig(), null);
		if (!c.enabled || !c.protect) exit(2);
		writePrivate(DIR + '/block.nft', protectionRules(c));
	} else if (ARGV[0] == 'render') {
		let c = validate(readConfig(), null);
		if (!c.enabled) exit(1);
		renderFiles(c, DIR + '/live');
	} else {
		print(sprintf('%J\n', handle(ARGV[0])));
	}
} catch (e) {
	if (ARGV[0] == 'render' || ARGV[0] == 'protection') exit(1);
	// Never put the input, password or parser stack in an RPC response.
	let msg = e.message ?? '操作失败。';
	if (match(msg, /^[a-zA-Z]/) && !match(msg, /^(Mihomo |UDP )/)) msg = '插件运行异常，请检查依赖和磁盘空间。';
	print(sprintf('%J\n', { ok: false, error: msg }));
}
