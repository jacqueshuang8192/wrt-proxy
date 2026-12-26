const bypass = '
		fib daddr type { local, broadcast, multicast } return
		ip daddr { 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16, 224.0.0.0/4, 240.0.0.0/4 } return
		ip6 daddr { ::/128, ::1/128, fc00::/7, fe80::/10, ff00::/8 } return
	';

// Only validated interface names and unicast MAC addresses enter nft syntax.
// The table is replaced as one transaction. fw4's own table is never edited.
export function rules(c, guardOnly) {
	const proxy = c.udp == 'proxy';
	const dns = c.dns == 'proxy';
	const matchClient = sprintf('iifname "%s" ether saddr @clients', c.device);
	// Protect core listeners before launching Mihomo. Never intercept clients
	// until the ports actually belong to the new process.
	let s = 'add table inet phoneproxy
delete table inet phoneproxy
table inet phoneproxy {
	set clients {
		type ether_addr
		elements = { ' + join(', ', c.macs) + ' }
	}
	chain protect {
		type filter hook input priority -10; policy accept;
		iifname "lo" return
		' + matchClient + ' ct status dnat return
		fib daddr type local meta l4proto { tcp, udp } th dport 17941 drop
';
	if (proxy) s += '		fib daddr type local meta l4proto { tcp, udp } th dport 17942 drop\n';
	if (dns) s += '		fib daddr type local meta l4proto { tcp, udp } th dport 17953 drop\n';
	s += '	}\n';
	if (guardOnly) return s + '}\n';

	s += '	chain selected_nat {\n';
	if (dns)
		s += '		meta l4proto { tcp, udp } th dport 53 counter redirect to :17953 comment "pp_dns"\n';
	else
		s += '		meta l4proto { tcp, udp } th dport 53 return\n';
	s += bypass + '
		meta l4proto tcp counter redirect to :17941 comment "pp_tcp"
	}
	chain preroute {
		type nat hook prerouting priority -105; policy accept;
		' + matchClient + ' jump selected_nat
	}
';
	if (proxy) {
		s += '	chain proxy_udp {
		udp dport 53 return
		' + bypass + '
		meta l4proto udp counter tproxy to :17942 meta mark set meta mark | 0x40000000 accept comment "pp_udp"
	}
	chain pp_mark {
		type filter hook prerouting priority -145; policy accept;
		' + matchClient + ' meta l4proto udp jump proxy_udp
	}
';
	}
	// Prevent forwarding a selected public UDP packet if tproxy does not
	// resolve a socket. Reject promptly so QUIC clients can retry over TCP.
	if (c.udp != 'direct') {
		s += '	chain block_udp {
		udp dport 53 return
		' + bypass + '
		counter reject with icmpx type port-unreachable comment "pp_block"
	}
	chain forward {
		type filter hook forward priority -10; policy accept;
		' + matchClient + ' meta l4proto udp jump block_udp
	}
';
	}
	return s + '}\n';
};

// Independent of the worker's table, so a procd respawn or an in-place
// restart cannot briefly forward public client connections outside Mihomo.
export function protectionRules(c) {
	let matchClient = sprintf('iifname "%s" ether saddr @clients', c.device);
	let s = 'add table inet phoneproxy_lock
delete table inet phoneproxy_lock
table inet phoneproxy_lock {
	set clients {
		type ether_addr
		elements = { ' + join(', ', c.macs) + ' }
	}
	chain outgoing {
		' + bypass + '
		' + (c.dns == 'router' ? 'th dport 53 return' : '') + '
		counter reject with icmpx type port-unreachable comment "pp_lock"
	}
	chain forward {
		type filter hook forward priority -5; policy accept;
		' + matchClient + ' meta l4proto { tcp, udp } jump outgoing
	}
';
	if (c.dns == 'proxy')
		s += '	chain input {
		type filter hook input priority -15; policy accept;
		' + matchClient + ' meta l4proto { tcp, udp } th dport 53 counter reject
	}
';
	return s + '}\n';
};
