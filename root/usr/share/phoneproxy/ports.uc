// Check the socket owners, not a log message: Mihomo can stay alive when an
// inbound fails to bind. Read procfs to avoid depending on an ip-full/ss build.
import * as fs from 'fs';
const opts = split(trim(fs.readfile('/var/run/phoneproxy/live/options')), ' ');
let wanted = { 'tcp:17941': true, 'udp:17941': true };
if (opts[0] == 'proxy') wanted['tcp:17942'] = wanted['udp:17942'] = true;
if (opts[1] == 'proxy') wanted['tcp:17953'] = wanted['udp:17953'] = true;
const pid = ARGV[1];

function sockets() {
	let found = {};
	for (let proto in ['tcp','tcp6','udp','udp6']) {
		let f = fs.open('/proc/net/' + proto);
		if (!f) continue;
		let line;
		while ((line = f.read('line')) != null) {
			let fields = split(trim(line), /[[:space:]]+/);
			if (fields[3] != (substr(proto,0,3) == 'tcp' ? '0A' : '07')) continue;
			let port = int(split(fields[1], ':')[1], 16);
			let key = substr(proto,0,3) + ':' + port;
			if (wanted[key]) found[key] = 'socket:[' + fields[9] + ']';
		}
		f.close();
	}
	return found;
}

if (ARGV[0] == 'free') exit(length(keys(sockets())) ? 1 : 0);
for (let i = 0; i < 70; i++) {
	if (!fs.stat('/proc/' + pid)) exit(1);
	let have = sockets();
	if (length(keys(have)) == length(keys(wanted))) {
		let fds = map(fs.glob('/proc/' + pid + '/fd/*'), p => fs.readlink(p));
		if (!length(filter(keys(have), k => index(fds, have[k]) < 0))) exit(0);
	}
	sleep(100);
}
exit(1);
