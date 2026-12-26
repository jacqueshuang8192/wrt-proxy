// Test-only ubus data for a VM with virtual Ethernet ports and no radio.
import { connect } from 'ubus';
import { readfile } from 'fs';
import * as uloop from 'uloop';
uloop.init();
const bus = connect();
const obj = bus.publish('hostapd.phoneproxy_lab', {
	get_clients: {
		call: function(req) {
			let clients = {
				'02:54:00:22:01:04': { assoc: true, authorized: true }
			};
			if (!readfile('/tmp/lab-phone-a-offline'))
				clients['02:54:00:22:01:03'] = { assoc: true, authorized: true };
			return { ssid: 'Lab-WiFi', clients: clients };
		}
	}
});
if (!obj) exit(1);
uloop.run();
