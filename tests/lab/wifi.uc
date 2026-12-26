// Test-only ubus data for a VM with virtual Ethernet ports and no radio.
import { connect } from 'ubus';
import * as uloop from 'uloop';
uloop.init();
const bus = connect();
const obj = bus.publish('hostapd.phoneproxy_lab', {
	get_clients: {
		call: function(req) {
			return { ssid: 'Lab-WiFi', clients: {
				'02:54:00:22:01:03': { assoc: true, authorized: true },
				'02:54:00:22:01:04': { assoc: true, authorized: true }
			} };
		}
	}
});
if (!obj) exit(1);
uloop.run();
