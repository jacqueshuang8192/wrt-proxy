import * as fs from 'fs';
import { connect } from 'ubus';
import { isMAC } from './config.uc';

export function devices() {
	const bus = connect();
	let all = {}, nets = {}, own = {}, lan = 'br-lan';
	function add(raw, info) {
		let mac = uc(raw ?? '');
		if (!isMAC(mac) || own[mac]) return;
		let row = all[mac] ?? { mac, name: '', ip: '', wifi: false };
		if (info.ip && (!row.ip || index(info.ip, ':') < 0)) row.ip = info.ip;
		if (info.name && info.name != '*') row.name = substr(info.name, 0, 96);
		if (info.device) row.device = info.device;
		if (info.wifi) {
			row.wifi = true;
			row.ssid = info.ssid || row.ssid || '';
		}
		all[mac] = row;
	}
	for (let dev in fs.lsdir('/sys/class/net')) {
		let m = trim(fs.readfile('/sys/class/net/' + dev + '/address') ?? '');
		if (m) own[uc(m)] = true;
	}
	for (let n in bus.call('network.interface', 'dump', {})?.interface ?? []) {
		let dev = n.l3_device ?? n.device;
		if (!dev || dev == 'lo' || match(n.interface, /^wan[0-9_]*$/) ||
		    match(dev, /^(wan|pppoe-wan)[0-9]*$/)) continue;
		if (n.interface == 'lan') lan = dev;
		nets[dev] = n.interface;
	}
	if (!length(keys(nets))) nets[lan] = 'lan';
	// Some proprietary Wi-Fi drivers expose only DHCP/neighbour data.
	// Keep such hosts selectable but don't label them associated stations.
	for (let line in split(fs.readfile('/tmp/dhcp.leases', 262144) ?? '', '\n')) {
		let a = split(line, /[[:space:]]+/);
		if (length(a) >= 4 && (!int(a[0]) || int(a[0]) > time()))
			add(a[1], { ip: a[2], name: a[3] });
	}
	// luci-rpc also locates non-default lease files used by some OEM builds.
	let leases = bus.call('luci-rpc', 'getDHCPLeases', {}) ?? {};
	for (let group in ['dhcp_leases', 'dhcp6_leases']) {
		for (let lease in leases[group] ?? []) {
			if (lease.macaddr)
				add(lease.macaddr, { ip: lease.ipaddr ?? lease.ip6addr, name: lease.hostname });
		}
	}
	let p = fs.popen('ip neigh show 2>/dev/null');
	if (p) {
		let line;
		while ((line = p.read('line')) != null) {
			let a = match(line, /^([^ ]+) dev ([^ ]+) lladdr ([0-9a-fA-F:]+) /);
			if (a && nets[a[2]] && !match(line, /FAILED|INCOMPLETE/))
				add(a[3], { ip: a[1], device: a[2] });
		}
		p.close();
	}
	for (let dev in bus.call('iwinfo', 'devices', {})?.devices ?? []) {
		let stations = bus.call('iwinfo', 'assoclist', { device: dev })?.results ?? [];
		if (!length(stations)) continue;
		let info = bus.call('iwinfo', 'info', { device: dev });
		if (info?.mode && !match(lc(info.mode), /^(master|ap)$/)) continue;
		for (let st in stations) add(st.mac, { wifi: true, ssid: info?.ssid });
	}
	for (let name in bus.list() ?? []) {
		if (!match(name, /^hostapd\./)) continue;
		let ap = bus.call(name, 'get_clients', {});
		for (let m, v in ap?.clients ?? {}) {
			if (v.assoc || v.authorized) add(m, { wifi: true, ssid: ap.ssid });
		}
	}
	const hints = bus.call('luci-rpc', 'getHostHints', {}) ?? {};
	for (let mac, row in all) {
		let hint = hints[mac] ?? hints[lc(mac)];
		if (hint?.name && !row.name) row.name = substr(hint.name, 0, 96);
		if (length(hint?.ipaddrs) && (!row.ip || index(row.ip, ':') >= 0))
			row.ip = hint.ipaddrs[0];
	}
	return { devices: values(all), interfaces: nets, lan };
};
