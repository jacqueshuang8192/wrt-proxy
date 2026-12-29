'use strict';
'require view';
'require rpc';
'require poll';
'require phoneproxy.importer as importer';
'require phoneproxy.monitor as monitor';
'require phoneproxy.admin as admin';
'require phoneproxy.routing as routing';
'require phoneproxy.outlets as outlets';
'require phoneproxy.traffic as flow';
'require phoneproxy.profiles as deviceProfiles';
'require phoneproxy.diagnose as diagnostics';
'require phoneproxy.tailscale as tailnet';

const call = (method, params = []) => rpc.declare({ object: 'phoneproxy', method, params });
const getSettings = call('get');
const getDevices = call('devices');
const getStatus = call('status');
const saveSettings = call('save', ['config']);
const disableService = call('disable');

// LuCI's E() interprets single strings as HTML. Always use a text node array
// for names, addresses, SSIDs, imported node labels and RPC error messages.
function el(tag, cls, content) {
	return E(tag, { 'class': cls || '' }, Array.isArray(content) ? content : [content ?? '']);
}
function button(label, cls, handler) {
	const b = el('button', 'pp-button ' + cls, label);
	b.type = 'button';
	b.addEventListener('click', handler);
	return b;
}
function input(id, placeholder, type = 'text') {
	return E('input', { type, id: 'pp-' + id, placeholder, 'class': 'pp-input',
		autocomplete: type === 'password' ? 'new-password' : 'off',
		spellcheck: 'false', autocapitalize: 'none' });
}
function field(label, control, hint) {
	const title = el('label', 'pp-label', label);
	title.htmlFor = control.id;
	const wrap = el('div', 'pp-field', [title, control]);
	if (hint) wrap.append(el('div', 'pp-muted', hint));
	return wrap;
}
function select(id, options, value) {
	const s = E('select', { id: 'pp-' + id, 'class': 'pp-input' });
	for (const [key, title] of options) s.append(new Option(title, key));
	s.value = value;
	return s;
}
// The icons and connection graphic are local SVG. Labels and values stay in
// the DOM, even on machines without external fonts or Internet access.
const symbols = {
	mesh:'M8 6a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM22 6a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM15 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM8 6h8M6.5 8.7l4 6.7m7-6.7-4 6.7',
	star:'m12 2 3.1 6.4 7 .9-5.1 5 1.2 7-6.2-3.4-6.2 3.4 1.2-7-5.1-5 7-.9z',
	copy:'M8 8h13v13H8zM16 4V3H3v13h1',
	apps:'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z',
	clock:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 7v5l4 2',
	diagnose:'M3 3v5a5 5 0 0 0 10 0V3M3 3h2m6 0h2M8 13v2a6 6 0 0 0 12 0v-3m2-2a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z',
	chart:'M3 3v18h18M8 15v-4m5 4V6m5 9V9',
	arrowUp:'M12 20V4m-6 6 6-6 6 6',
	arrowDown:'M12 4v16m-6-6 6 6 6-6',
	edit:'M4 16 16 4l4 4L8 20l-5 1 1-5Zm10-10 4 4',
	trash:'M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7',
	grid:'M3 3h7v9H3zM14 3h7v5h-7zM3 16h7v5H3zM14 12h7v9h-7z',
	devices:'M11 17H4a2 2 0 0 1-2-2V5c0-1 1-2 2-2h14a2 2 0 0 1 2 2v2M6 21h5M9 17v4M15 10h7v11h-7zM18 18h1',
	phone:'M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2Zm4 17h2',
	panel:'M4 4h16a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1ZM9 4v16',
	panels:'M3 12V4h8M21 12v8h-8M10 16l4-8M4 19h4v-4H4zM16 5h4v4h-4z',
	cpu:'M6 6h12v12H6zm3-3v3m6-3v3m-6 12v3m6-3v3M3 9h3m-3 6h3m12-6h3m-3 6h3M10 10h4v4h-4z',
	sun:'M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1',
	moon:'M20.5 14A9 9 0 0 1 10 3.5 9 9 0 1 0 20.5 14Z',
	chevron:'m9 6 6 6-6 6',back:'m11 5-7 7 7 7M4 12h16',
	circleCheck:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0Zm-13 0 3 3 5-6',
	alert:'M12 3 1.8 20h20.4zM12 9v5m0 3v.1',
	download:'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
	pulse: 'M2 12h5l3-8 4 16 3-8h5',
	globe:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM3 12h18M12 3c5 5 5 13 0 18-5-5-5-13 0-18Z',
	hash:'M10 4 7 20M17 4l-3 16M5 9h15M4 15h15',
	user:'M16 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0ZM4 21v-1c0-3 3.5-5 8-5s8 2 8 5v1',
	eye:'M2 12S6 5 12 5s10 7 10 7-4 7-10 7S2 12 2 12Zm13 0a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z',
	eyeOff:'M3 3l18 18M9 5.5A10 10 0 0 1 12 5c6 0 10 7 10 7a19 19 0 0 1-3.1 3.9M6 7a21 21 0 0 0-4 5s4 7 10 7c1.7 0 3.3-.6 4.6-1.4M10 10a3 3 0 0 0 4 4',
	filter:'M3 5h18L14 13v5l-4 2v-7z',
	at:'M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0Zm0-4v6c0 3.5 5 2 5-2A9 9 0 1 0 17 19',
	save:'M5 3h11l5 5v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2ZM7 3v6h9V3M8 21v-7h8v7',
	parse:'M8 6l-6 6 6 6m8-12 6 6-6 6m-2-15-4 18',
	switchNode:'M4 7h16l-4-4M20 17H4l4 4',
	loader:'M12 3a9 9 0 1 1-9 9',
	route: 'M4 6h10a4 4 0 0 1 0 8h-4a3 3 0 0 0 0 6h8M4 3v6M16 17l3 3-3 3',
	arrow: 'M4 12h15m-6-6 6 6-6 6',
	reload: 'M20 11a8 8 0 0 0-14-4L4 9m0-5v5h5M4 13a8 8 0 0 0 14 4l2-2m0 5v-5h-5',
	power: 'M12 3v9M6 6.4a8.5 8.5 0 1 0 12 0',
	check: 'm5 12 4.5 4.5L19 7',
	plus: 'M5 12h14M12 5v14',
	search: 'M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 1 1 13 0ZM15.5 15.5 21 21',
	wifi: 'M2 8.5a15 15 0 0 1 20 0M5.5 12a10 10 0 0 1 13 0M9 15.5a4.8 4.8 0 0 1 6 0M11.8 19h.4',
	lan: 'M5 4h14v11H5zM12 15v5M8 20h8',
	offline: 'M3 3l18 18M8.5 5.2A15 15 0 0 1 22 8.5M2 8.5A15 15 0 0 1 5 6.4M5.5 12a10 10 0 0 1 3.3-1.9M14 10a10 10 0 0 1 4.5 2M9 16a5 5 0 0 1 5-1M12 19h.1',
	upload: 'M12 16V4m-5 5 5-5 5 5M4 15v5h16v-5',
	link: 'M10 13a4 4 0 0 0 6 0l4-4a4 4 0 0 0-5.7-5.6l-2 2M14 11a4 4 0 0 0-6 0l-4 4a4 4 0 0 0 5.7 5.6l2-2',
	down: 'm6 9 6 6 6-6',
	settings: 'M3 7h4m6 0h8M3 17h8m6 0h4M13 7a3 3 0 1 1-6 0 3 3 0 0 1 6 0ZM17 17a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z',
	lock: 'M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3M12 14v3',
	node: 'M12 2 3 7v10l9 5 9-5V7zM3 7l9 5 9-5M12 12v10',
	close: 'M6 6l12 12M6 18 18 6',
	undo: 'M4 10h10a5 5 0 0 1 0 10h-3M9 5l-5 5 5 5',
	info: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 11v5M12 7.5v.1'
};

function icon(key) {
	const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
	const path = document.createElementNS(svg.namespaceURI,'path');
	svg.setAttribute('viewBox','0 0 24 24');
	svg.setAttribute('aria-hidden','true');
	svg.setAttribute('class','pp-ico pp-i-' + key);
	path.setAttribute('d',symbols[key]);
	svg.append(path);
	return svg;
}

function describe(node, text) {
	node.setAttribute('aria-label', text);
	node.title = text;
	return node;
}

function disclosure(label, cls, body) {
	const summary = el('summary', '', [label, icon('down')]);
	return el('details', cls, [summary, ...body]);
}

// Keep real controls for label activation, autofill and mobile pickers.
// Only their surrounds, icons and interaction states are custom.
function styleControl(control, symbol) {
	const selectBox = control.tagName === 'SELECT';
	const secret = control.type === 'password';
	const searchable = control.type === 'search';
	const frame = el('div','pp-control');
	control.before(frame);
	frame.append(control);
	if (symbol) {
		frame.classList.add('has-prefix');
		frame.append(icon(symbol));
	}
	if (selectBox) {
		frame.classList.add('has-suffix');
		frame.append(el('span','pp-select-arrow',icon('down')));
	} else if (secret || searchable) {
		const label = control.id === 'pp-url' ? '代理链接' : control.id === 'pp-subscription' ? '订阅链接' : '密码';
		const action = button('', 'pp-inside', () => {
			if (searchable) {
				control.value = '';
				control.dispatchEvent(new Event('input',{bubbles:true}));
			} else {
				control.type = control.type === 'password' ? 'text' : 'password';
				sync();
			}
			control.focus({preventScroll:true});
		});
		function sync() {
			const visible = control.type === 'text';
			action.hidden = searchable && !control.value;
			action.disabled = !control.value;
			action.replaceChildren(icon(searchable ? 'close' : visible ? 'eyeOff' : 'eye'));
			describe(action,searchable ? '清空搜索' : (visible ? '隐藏' : '显示') + label);
			if (secret) action.setAttribute('aria-pressed',String(visible));
		}
		frame.classList.add('has-suffix');
		frame.append(action);
		control.addEventListener('input',sync);
		control.addEventListener('pp-reset',() => {
			if (secret) control.type = 'password';
			sync();
		});
		sync();
	}
}

function clearInvalid(control) {
	if (!control?.hasAttribute('aria-invalid')) return;
	const id = control.getAttribute('aria-errormessage');
	control.removeAttribute('aria-invalid');
	control.removeAttribute('aria-errormessage');
	if (id) control.getRootNode().getElementById(id)?.remove();
}

function invalid(control, message) {
	clearInvalid(control);
	const hint = el('div','pp-field-error',[icon('info'),message]);
	hint.id = control.id + '-error';
	control.setAttribute('aria-invalid','true');
	control.setAttribute('aria-errormessage',hint.id);
	const frame = control.closest('.pp-control') || control;
	const row = frame.parentElement;
	(row.classList.contains('pp-row') ? row : frame).after(hint);
	control.focus();
	// A sticky action bar can move up after a validation message is shown.
	requestAnimationFrame(() => {
		const top = control.closest('.pp')?.querySelector('.pp-footer')?.getBoundingClientRect().top ?? innerHeight;
		if (hint.getBoundingClientRect().bottom > top || control.getBoundingClientRect().top < 65)
			control.scrollIntoView({block:'center'});
	});
}

function makeToggle(label, value, compact = false) {
	const box = E('input',{type:'checkbox'});
	box.checked = value;
	if (!compact) box.setAttribute('role','switch');
	const toggle = el('span',compact ? 'pp-square' : 'pp-switch', compact ? icon('check') : '');
	return {box, label:el('label','pp-check' + (compact ? ' pp-clear' : ''),[
		box,toggle,el('span','pp-check-text',label)
	])};
}

const modeLabel = { tailscale:'Tailscale', subscription:'订阅', mihomo: 'Mihomo', socks5: 'SOCKS5', http: 'HTTP' };

return view.extend({
	handleSave: null, handleSaveApply: null, handleReset: null,

	load() {
		return Promise.all([
			getSettings().then(data=>outlets.load(data)),
			L.resolveDefault(getDevices(), { devices: [], failed: true }),
			L.resolveDefault(importer.prepare().then(() => true), false)
		]);
	},

	render([first, inventory, importReady]) {
		if (!first.config)
			return el('p', 'alert-message error', first.error || '无法读取手机代理配置。请检查 rpcd。');

		const root = el('div', 'pp');
		const readonly = !L.hasViewPermission();
		let saved = first.config, status = first.status, busy = false, feedEvent = first.status.feedEvent;
		let selected = new Set(saved.macs);
		let mode = saved.mode, nodes = [], savedNode = null;
		let shell, policy, profiles, matcher, tail;
		const listSelected=()=>[...selected].map(mac=>inventory.devices?.find(d=>d.mac===mac)||{mac});
		const named=d=>({...d,name:profiles?.alias(d.mac)||d.name});
		const devices=()=>listSelected().map(named);
		const state = el('span', 'pp-state');
		const coreState = el('span', 'pp-core');
		const stop = button([icon('power'), '停用代理'], 'pp-stop', () => apply('disable'));
		const error = el('div', 'pp-notice');
		const message = el('span', '');
		error.append(message,describe(button(icon('close'),'pp-icon-button',() => error.hidden=true),'关闭提示'));
		error.setAttribute('role','status');
		error.hidden = true;
		const coreNote = el('div','pp-warning');
		const logCount=el('span','pp-log-count');
		const tracker=monitor.create({el,button,icon,select,styleControl,notice,onChange:updateEvidence,onHits:hits=>policy?.updateHits(hits),
			visit:(key,mac)=>shell.visit(key,mac)},first,inventory,readonly);
		let eventRows=[], eventTime=0;
		function updateEvidence(rows,time=eventTime){
			eventTime=time;
			eventRows=rows;
			logCount.textContent=rows.length?String(rows.length):'';
			logCount.hidden=!rows.length;
			for(const el of root.querySelectorAll('[data-evidence]')){
				const mac=el.dataset.evidence;
				const recent=rows.find(r=>r.mac===mac && time-r.last<120);
				const count=status.perDevice?.[mac];
				const hit=(count?.tcp||0)+(count?.udp||0);
				const live=saved.enabled&&status.state==='running'&&saved.macs.includes(mac)&&!saved.profiles?.[mac]?.paused;
				el.hidden=!live;
				el.nextElementSibling.hidden=live;
				if(live){
					const label=recent?.state==='idle'?'空连接':recent?.state==='received'?(recent.route==='direct'?'直连回传':recent.route==='proxy'&&recent.node?'代理回传':'已回传'):
						recent?.state==='rejected'?'已拒绝':recent?.state==='pending'?'连接中':recent?'未回传':
						hit?'仅命中':'未命中';
					el.textContent=label;
					el.dataset.state=recent?.state==='received'?'ok':recent&&!['pending','idle','rejected'].includes(recent.state)?'bad':'idle';
					el.title=recent ? '查看这台设备的连接日志' : '近两分钟没有收到连接记录，规则计数仅代表命中';
				}
			}
		}
		const left = el('section','pp-section pp-devices');
		const right = el('section','pp-section pp-server');
		const stack = el('div','pp-stack',[right]);
		const settings = el('fieldset','pp-settings',[left, stack]);
		settings.disabled = readonly;
		const refresh = describe(button([icon('reload'),'刷新'],'pp-refresh', async () => {
			refresh.disabled = true;
			refresh.setAttribute('aria-busy','true');
			try {
				const fresh = await getDevices();
				if (!Array.isArray(fresh.devices)) throw new Error();
				inventory = fresh;
				tracker.update(saved,status,inventory);
				syncInterfaces(iface.value);
				renderDevices();
				notice('已刷新设备列表，保留了你的选择。');
			} catch { notice('无法刷新设备列表，仍可手动填写 MAC。', true); }
			finally {
				refresh.disabled = false;
				refresh.removeAttribute('aria-busy');
			}
		}), '刷新设备');
		const chosen = el('span','pp-count');
		chosen.setAttribute('aria-live','polite');
		const title = el('div','pp-heading',[el('h3','','局域网设备'),chosen,refresh]);
		const search = describe(input('search','名称、IP 或 MAC','search'),'搜索设备');
		const scope = describe(select('scope',[['all','全部'],['wifi','仅 Wi-Fi'],['selected','已选']],'all'),'筛选设备');
		const toolbar = el('div','pp-tools',[el('div','pp-search',[search]),scope]);
		search.oninput = scope.onchange = () => renderDevices();
		const list = el('div','pp-list');
		const mac = describe(input('mac','02:11:22:33:44:55'),'手动填写 MAC 地址');
		const macError = el('div','pp-invalid');
		macError.setAttribute('role','alert');
		macError.id = 'pp-mac-msg';
		mac.setAttribute('aria-describedby',macError.id);
		const add = button([icon('plus'),'添加'],'pp-secondary',() => {
			try {
				const addr = importer.normalizeMAC(mac.value);
				if (selected.has(addr)) throw new Error('这台设备已在选择列表中。');
				if (selected.size >= 32) throw new Error('最多可以选择 32 台设备。');
				selected.add(addr);
				mac.value = search.value = macError.textContent = '';
				scope.value = 'all';
				manualDevice.open = false;
				renderDevices();
				list.scrollTop = 0;
				updateDraft();
			} catch (e) {
				mac.setAttribute('aria-invalid','true');
				macError.textContent = e.message;
				mac.focus();
			}
		});
		mac.oninput = () => { clearInvalid(mac); macError.textContent = ''; };
		mac.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); add.click(); } };
		const manualDevice = disclosure(el('span','pp-row',[icon('plus'),'手动添加 MAC']),'pp-manual',[
			el('div','pp-row',[mac,add]),macError,
			el('div','pp-muted','使用手机在当前 Wi-Fi 下显示的地址。建议为此网络固定私有地址。')
		]);
		const columns=el('div','pp-device-columns',['设备','IP 地址','Wi-Fi 地址','接入方式','连接情况'].map(t=>el('span','',t)));
		const reconnect = el('div','pp-reconnect',[icon('wifi'),
			el('div','',[el('strong','','断线后保留选择'),
				el('p','pp-muted','同一 MAC 地址重新连接后自动沿用代理，IP 变化不影响分流。若手机轮换私有地址，请点「重新绑定」，并为这个 Wi-Fi 使用固定私有地址。')])]);
		const repairNote=el('p','pp-muted pp-repaired');
		reconnect.lastChild.append(repairNote);
		const assignLink=button([icon('settings'),'编辑设备策略'],'pp-secondary',()=>shell.visit('profiles'));
		left.append(title,toolbar,columns,list,el('div','pp-device-exits',[manualDevice,assignLink]),reconnect);
		// A rotating private address is a new identity. Exchanging it is an
		// explicit draft edit, never an automatic match by hostname or IP.
		function rebind(d) {
			if (busy || readonly || !selected.has(d.mac)) return;
			const dialog = E('dialog',{'class':'pp-rebind-dialog','aria-labelledby':'pp-rebind-title'});
			const header = el('h3','','重新绑定设备');
			header.id='pp-rebind-title';
			const candidates = (inventory.devices || []).filter(v => !selected.has(v.mac) && (v.wifi || v.reachable));
			const target = select('rebind-target',[
				['','选择当前连接的设备'],
				...candidates.map(v => [v.mac,[v.name || v.ip || '未命名设备',v.mac].join(' · ')]),
				['manual','手动输入新 MAC 地址']
			],candidates.length ? '' : 'manual');
			const address = input('rebind-mac','02:11:22:33:44:55');
			const typed = field('新 MAC 地址',address);
			const hint = el('p','pp-muted','核对手机在当前 Wi-Fi 下使用的 MAC 地址。保存后，旧地址将不再使用此代理。');
			const close = () => dialog.close();
			const cancel = button('取消','pp-secondary',close);
			const confirm = button('替换地址','pp-primary',() => {
				try {
					const addr = importer.normalizeMAC(target.value==='manual' ? address.value : target.value);
					if (selected.has(addr)) throw new Error('这个地址已被选中，请选择其他地址。');
					if (!selected.has(d.mac)) throw new Error('设备选择已变化，请重新打开。');
					exits.bind(d.mac,addr);profiles.bind(d.mac,addr);
					selected = new Set([...selected].map(m => m===d.mac ? addr : m));
					search.value = '';
					scope.value = 'selected';
					close();
					renderDevices();
					updateDraft();
					notice('已将 '+d.mac+' 换为 '+addr+'，保存后生效。');
				} catch (e) { invalid(target.value==='manual' ? address : target,e.message); }
			});
			function update() {
				clearInvalid(target);
				clearInvalid(address);
				typed.hidden = target.value !== 'manual';
				confirm.disabled = !target.value || (!typed.hidden && !address.value.trim());
			}
			dialog.append(el('div','pp-section-head',[header,describe(button(icon('close'),'pp-icon-button',close),'关闭')]),
				el('p','pp-muted','原设备 · '+[d.name,d.mac].filter(Boolean).join(' · ')),
				field('新设备',target),typed,hint,el('div','pp-row',[cancel,confirm]));
			root.append(dialog);
			styleControl(target,'devices');
			styleControl(address,'at');
			target.onchange=() => { update(); if(!typed.hidden)address.focus(); };
			address.oninput=update;
			address.onkeydown=e=>{if(e.key==='Enter'){e.preventDefault();confirm.click();}};
			dialog.addEventListener('close',() => dialog.remove(),{once:true});
			update();
			dialog.showModal();
			(typed.hidden ? target : address).focus();
		}


		function sameMACs() {
			return selected.size === saved.macs.length && saved.macs.every(addr => selected.has(addr));
		}
		function updateDeviceCount() {
			const seen = new Set((inventory.devices || []).map(d => d.mac));
			for (const addr of selected) seen.add(addr);
			chosen.textContent = '已选 ' + selected.size + ' / ' + seen.size;
			chosen.title = '已选择 ' + selected.size + ' 台，共 ' + seen.size + ' 台设备';
		}
		function renderDevices() {
			const focused = shell?.tree.activeElement;
			const previous = list.contains(focused) ? focused.closest('[data-mac]')?.dataset.mac : null;
			search.dispatchEvent(new Event('pp-reset'));
			const clients = new Map((inventory.devices || []).map(d => [d.mac, d]));
			for (const addr of selected)
				if (!clients.has(addr)) clients.set(addr,{ mac: addr, manual: true });
			const query = search.value.trim().toLowerCase();
			const rows = Array.from(clients.values()).sort((a,b) =>
				(+selected.has(b.mac) - +selected.has(a.mac)) ||
				(Number(!!b.wifi) - Number(!!a.wifi)) ||
				(Number(!!b.name) - Number(!!a.name)) || (a.name || a.mac).localeCompare(b.name || b.mac));
			list.replaceChildren();
			updateDeviceCount();
			for (const d of rows) {
				if (scope.value === 'wifi' && !d.wifi || scope.value === 'selected' && !selected.has(d.mac)) continue;
				const terms = [profiles?.alias(d.mac),d.name,d.ip,d.mac,d.ssid,d.mac.replaceAll(':',''),d.mac.replaceAll(':','-')];
				if (query && !terms.join(' ').toLowerCase().includes(query)) continue;
				const box = E('input',{type:'checkbox'});
				box.checked = selected.has(d.mac);
				const label = profiles?.alias(d.mac) || d.name || '未命名设备';
				const identity = el('div','pp-identity',[
					el('strong','',label),
					el('span','pp-address',d.ip || '暂无地址'),el('span','pp-hardware',d.mac)
				]);
				const kind = d.wifi ? (d.ssid || 'Wi-Fi') : d.reachable ? '近期可达' : d.manual ? '离线保留' : '未确认在线';
				const glyph = el('span','pp-glyph',icon(d.wifi ? 'wifi' : d.manual ? 'offline' : 'lan'));
				const row = el('label','pp-client',[box,el('span','pp-tick',icon('check')),glyph,identity,el('span','pp-kind',kind)]);
				row.classList.toggle('is-checked',box.checked);
				row.title = [label,d.ip,d.mac,kind].filter(Boolean).join(' · ');
				box.onchange = () => {
					if (box.checked && selected.size >= 32) {
						box.checked = false;
						return notice('最多可以选择 32 台设备。',true);
					}
					if (box.checked) selected.add(d.mac);
					else selected.delete(d.mac);
					updateDeviceCount();
					row.classList.toggle('is-checked',box.checked);
					bind.hidden=!box.checked;
					if (!box.checked && (scope.value === 'selected' || d.manual)) renderDevices();
					updateDraft();
				};
				const evidence=button('','pp-evidence',()=>shell.visit('logs',d.mac));
				evidence.dataset.evidence=d.mac;
				evidence.hidden=true;
				const noLog=el('span','pp-offline',saved.profiles?.[d.mac]?.paused?'已暂停':'—');
				const bind = button('重新绑定','pp-link pp-rebind',() => rebind(d));
				bind.title='更换 '+d.mac+' 的绑定地址';
				bind.hidden=!box.checked;
				const entry=el('div','pp-device-entry',[row,el('div','pp-entry-end',[evidence,noLog,bind])]);
				entry.dataset.mac=d.mac;
				list.append(entry);
				if(previous===d.mac){
					const ref=focused.matches('input') ? box : focused.matches('.pp-rebind') ? bind : evidence;
					queueMicrotask(()=>ref.focus({preventScroll:true}));
				}
			}
			updateEvidence(eventRows);
			if (!list.childElementCount) {
				const filtered = query || scope.value !== 'all';
				const desc = filtered ? '没有符合筛选条件的设备' :
					inventory.failed || inventory.error ? '暂时无法读取设备列表' : '暂未发现设备';
				const action = button(filtered ? '显示全部设备' : '手动填写地址','pp-link',() => {
					if (filtered) {
						search.value = '';
						scope.value = 'all';
						renderDevices();
					} else {
						manualDevice.open = true;
						mac.focus();
					}
				});
				list.append(el('div','pp-empty',[icon(filtered ? 'search' : 'wifi'),el('span','',desc),action]));
			}
		}

		const tabs = el('div', 'pp-tabs');
		tabs.setAttribute('role', 'group');
		tabs.setAttribute('aria-label', '代理类型');
		for (const [key, label] of [['subscription','订阅'], ['mihomo','Mihomo'], ['socks5','SOCKS5'], ['http','HTTP'], ['tailscale','Tailscale']]) {
			const tab = button(label, 'pp-tab', () => changeMode(key));
			tab.dataset.mode = key;
			tabs.append(tab);
		}
		function subMode(){return mode==='subscription';}
		const tailNodes=()=>tail?.nodes()||first.tailscale||[];
		const tailSelect=select('ts-primary',[],'');
		const tailPanel=el('div','pp-ts-primary',[
			field('主出口',tailSelect,'用作默认出口。单台设备可以在「设备策略」里单独选择。'),
			button([icon('mesh'),'管理 Tailscale 出口',icon('chevron')],'pp-secondary',()=>shell.visit('tailscale'))]);
		styleControl(tailSelect,'mesh');
		function syncTailOptions(id=tailSelect.value){
			const rows=tailNodes();
			tailSelect.replaceChildren(new Option(rows.length?'选择出口':'请先添加并授权出口',''),
				...rows.map(n=>new Option(n.name+' · '+n.exit,n.id)));
			tailSelect.value=rows.some(n=>n.id===id)?id:'';
		}
		let previousTail='';
		tailSelect.onchange=()=>{
			const id=tailSelect.value;tailSelect.value=previousTail;
			exits.tailPrimary(id);previousTail=tailSelect.value=id;updateTransport();
		};
		function useTailPrimary(n,stay=false){
			exits.tailPrimary(n.id);
			previousTail=tailSelect.value=n.id;changeMode('tailscale');
			if(!stay){shell.visit('nodes');notice('已选择 Tailscale 主出口，保存后生效。');}
		}
		const exits=outlets.create({
			tailId:()=>tailSelect.value,tailNodes,
			root,el,icon,button,describe,field,input,select,styleControl,makeToggle,notice,readonly,
			routing:key=>policy?.value(key)||saved.routing,policies:()=>policy?.all()||[saved.routing],
			network:key=>profiles.network(key),syncGroups:()=>syncGroups(),mode:()=>mode,visit:key=>shell.visit(key),busy:()=>busy,changed:updateTransport,busyChanged:()=>showStatus(status),
			nodeName:()=>mode==='tailscale'?tailNodes().find(n=>n.id===tailSelect.value)?.name:mode==='mihomo'?nodes[Number(pick.value)]?.name||savedNode?.name:
				subMode()?(saved.mode==='subscription'?saved.node?.name:null):server.value,
			selected:devices,
			udp:()=>udp.value
		},first);
		const subPanel=exits.sub;
		const selectedSubscription=exits.primary;

		const imported = el('div','pp-import');
		const raw = E('textarea', { rows:4, id:'pp-yaml', 'class':'pp-input', spellcheck:'false',
			autocomplete:'off', placeholder:'粘贴 Mihomo / Clash 配置、proxies 列表或单个节点' });
		const file = E('input',{type:'file',accept:'.yaml,.yml,.json,.txt'});
		file.hidden = true;
		const pick = select('pick', [], '');
		const picker = field('使用节点', pick);
		const filterNodes = describe(input('nodes','搜索节点名称或协议','search'),'搜索节点');
		const found = el('span','pp-found');
		const yamlHint = el('div','pp-muted','在浏览器本地解析，只保存选中的节点。原配置的规则、端口和 TUN 不会导入。');
		const currentName = el('strong','');
		const currentType = el('span','pp-muted');
		const replaceNode = button([icon('switchNode'),'更换节点'],'pp-change-node',() => {
			fileToken++;
			editor.hidden = !editor.hidden;
			if (editor.hidden) discardImport();
			else raw.focus();
			replaceNode.replaceChildren(icon(editor.hidden ? 'switchNode' : 'close'),editor.hidden ? '更换节点' : '取消更换');
			updateDraft();
		});
		const current = el('div','pp-current',[icon('node'),el('div','pp-identity',[currentName,currentType]),replaceNode]);
		const parseButton = button([icon('parse'),'解析节点'],'pp-parse',() => {
			try { parse(); } catch (e) { invalid(raw,e.message); notice(e.message,true); }
		});
		const browse = button([icon('upload'),'选择文件'],'pp-secondary',() => file.click());
		const yamlField = field('Mihomo 配置',raw);
		const codeMeta = el('span','pp-code-format','YAML / JSON');
		yamlField.querySelector('label').append(codeMeta);
		const editor = el('div','pp-editor',[yamlField,el('div','pp-row',[browse,parseButton,file])]);
		const results = el('div','pp-results',[found,filterNodes,picker]);
		imported.append(current,editor,results,yamlHint);

		function populateNodes() {
			const value = pick.value;
			const query = filterNodes.value.trim().toLowerCase();
			pick.replaceChildren();
			const choices = document.createDocumentFragment();
			for (const [i,n] of nodes.entries()) {
				if (query && !(n.name + ' ' + n.type).toLowerCase().includes(query)) continue;
				choices.append(new Option(n.name + ' · ' + n.type.toUpperCase(),String(i)));
			}
			pick.append(choices);
			if (value && Array.from(pick.options).some(o => o.value === value)) pick.value = value;
			found.textContent = query ? '匹配 ' + pick.length + ' / ' + nodes.length + ' 个节点' : '已解析 ' + nodes.length + ' 个节点';
			pick.disabled = !pick.length;
			updateTransport();
		}
		function discardImport() {
			clearInvalid(raw);
			raw.value = filterNodes.value = '';
			nodes = [];
			results.hidden = true;
			pick.replaceChildren();
			editor.hidden = !!savedNode;
			current.hidden = !savedNode;
			replaceNode.replaceChildren(icon('switchNode'),'更换节点');
			updateTransport();
		}
		function parse() {
			clearInvalid(raw);
			nodes = [];
			results.hidden = true;
			pick.replaceChildren();
			nodes = importer.parseNodes(raw.value);
			filterNodes.hidden = nodes.length < 8;
			filterNodes.parentElement.hidden = filterNodes.hidden;
			filterNodes.value = '';
			filterNodes.dispatchEvent(new Event('pp-reset'));
			results.hidden = false;
			error.hidden = true;
			populateNodes();
		}
		let fileToken = 0;
		async function readFile(f) {
			if (!f || readonly || busy) return;
			const token = ++fileToken;
			try {
				if (f.size > 2097152) throw new Error('文件超过 2 MiB，请只粘贴节点部分。');
				const data = await f.text();
				if (token !== fileToken || busy || mode !== 'mihomo') return;
				raw.value = data;
				parse();
			} catch (e) { notice(e.message,true); }
			finally { file.value = ''; updateDraft(); }
		}
		file.onchange = () => readFile(file.files[0]);
		raw.ondragover = e => {
			if (e.dataTransfer.types.includes('Files')) {
				e.preventDefault();
				raw.classList.add('is-dragging');
			}
		};
		raw.ondragleave = () => raw.classList.remove('is-dragging');
		raw.onkeydown = e => {
			if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') { e.preventDefault(); parseButton.click(); }
		};
		raw.ondrop = e => {
			raw.classList.remove('is-dragging');
			if (e.dataTransfer.files.length) {
				e.preventDefault();
				readFile(e.dataTransfer.files[0]);
			}
		};
		pick.onchange = updateTransport;
		filterNodes.oninput = populateNodes;
		raw.oninput = () => {
			fileToken++;
			nodes = [];
			results.hidden = true;
			updateTransport();
		};

		const manual = el('div','pp-proxy');
		const server = input('server','IP 或域名');
		const port = input('port','1080','number');
		port.min = 1; port.max = 65535;
		port.inputMode = 'numeric';
		const user = input('user','选填');
		const password = input('password','选填','password');
		const tls = makeToggle('通过 TLS 连接代理服务器',false);
		const credentialNote = el('div','pp-muted','如果服务器、端口、账号或 TLS 设置有变，请重新输入密码。');
		const clear = makeToggle('清除已保存的密码',false,true);
		const url = describe(input('url','粘贴 socks5://、http:// 或 https:// 地址','password'),'代理 URL');
		const readURL = button(['填入',icon('arrow')],'pp-secondary',() => {
			try {
				const n = importer.parseURL(url.value);
				changeMode(n.type);
				server.value = n.server;
				port.value = n.port;
				user.value = n.username;
				password.value = n.password;
				clear.box.checked = !n.password;
				tls.box.checked = n.tls;
				url.value = '';
				for (const ctl of [url,password,server,port]) { clearInvalid(ctl); ctl.dispatchEvent(new Event('pp-reset')); }
				paste.open = false;
				error.hidden = true;
				updateDraft();
			} catch (e) { notice(e.message,true); invalid(url,e.message); }
		});
		url.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); readURL.click(); } };
		const paste = disclosure(el('span','pp-row',[icon('link'),'从代理链接填入']),'pp-paste',[el('div','pp-row',[url,readURL])]);
		manual.append(paste,el('div','pp-pair pp-host',[field('服务器',server),field('端口',port)]),
			el('div','pp-pair',[field('用户名',user),field('密码',password)]),clear.label,tls.label,credentialNote);
		right.append(el('div','pp-heading',[el('h3','','代理设置')]),tabs,subPanel,imported,manual,tailPanel);

		const iface = select('iface',[],'');
		const defaultDevice = () => saved.revision ? saved.device : (inventory.lan || 'br-lan');
		function syncInterfaces(dev) {
			const nets = Object.entries(inventory.interfaces || {});
			if (!nets.some(([name]) => name === dev)) nets.push([dev,'']);
			iface.replaceChildren(...nets.map(([name, net]) => new Option(net ? net + ' · ' + name : name, name)));
			iface.value = dev;
		}
		const udp = select('udp', [
			['block','阻止公网 UDP'],['proxy','通过节点转发 UDP'],['direct','允许 UDP 直连']
		],saved.udp);
		const dns = select('dns',[['router','沿用原有 DNS'],['proxy','通过代理查询 DNS']],saved.dns);
		const protect = makeToggle('断线保护',!!saved.protect);
		const protection = el('div','pp-protection',[protect.label,
			el('div','pp-muted','服务重启或内核退出时，阻止所选设备的公网 TCP 和 UDP 直连。手动停用后解除。沿用原有 DNS 时，53 端口仍可直连。')]);
		let requestedUDP = saved.udp;
		const udpHint = el('div','pp-muted');
		const dnsHint = el('div','pp-muted');
		const advanced = el('section','pp-advanced',[el('h3','','网络选项'),
			el('div','pp-network',[field('入站设备',iface),el('div','',[field('UDP 处理',udp),udpHint]),
				el('div','',[field('DNS 处理',dns),dnsHint])]),protection]);
		stack.append(advanced);
		const common={root,el,icon,button,describe,input,field,select,makeToggle,styleControl,readonly,notice,
			visit:(key,mac)=>shell.visit(key,mac),dns:()=>dns.value,udp:()=>udp.value};
		profiles=deviceProfiles.create({...common,list:listSelected,assigned:exits.assigned,assign:exits.assign,
			choices:exits.selectionOptions,addChoices:exits.addChoices,protected:()=>protect.box.checked,saved:()=>saved.macs,
			shared:()=>policy?.value()||saved.routing,changed:()=>{updateTransport();renderDevices();}},saved.profiles);
		const diagnose=diagnostics.create({...common,list:()=>inventory.devices||[],saved:()=>saved});
		tail=tailnet.create({...common,exits,devices,profiles,
			online:()=> (inventory.devices||[]).filter(d=>d.wifi||d.reachable).map(named),
			include(macs){for(const addr of macs)selected.add(addr);renderDevices();},
			isPrimary:id=>mode==='tailscale'&&tailSelect.value===id,
			usePrimary:useTailPrimary,needsDefault:()=>!saved.node&&mode==='mihomo'&&!raw.value.trim(),
			syncNodes(){syncTailOptions();exits.refresh();updateDraft();},
			busy:()=>busy||exits.wait(),busyChanged:()=>showStatus(status),changed:updateTransport},first.tailscale);
		policy=routing.create({...common,exits,profiles,devices,changed:updateTransport,scopeChanged:key=>matcher?.focus(key)},first.geo,saved.routing);
		settings.append(tail.section,profiles.section,policy.section,policy.apps,exits.section,exits.groups,diagnose.section);
		matcher=outlets.matcher({...common,policy:policy.value,network:profiles.network,
			selected:devices,predicted:exits.predicted,targetName:exits.targetName});
		policy.section.append(matcher.box);
		const brief = el('div','pp-brief');
		const enable = button('保存并启用','pp-primary',() => apply('enable'));
		const draft = button([icon('save'),'仅保存'],'pp-secondary',() => apply('draft'));
		const reset = button([icon('undo'),'还原'],'pp-secondary',() => { resetFields(); error.hidden=true; });
		const pending = el('span','pp-pending','未保存');
		const actions = el('div','pp-actions',[
			el('div','pp-summary',[pending,brief]),el('div','pp-controls',[reset,draft,enable])
		]);
		const footer=el('div','pp-footer',[error,actions]);
		function isDirty() {
			const manualChanged = mode !== 'mihomo' && mode!=='tailscale' && !subMode() && (
				server.value !== (saved.node?.server || '') ||
				port.value !== String(saved.node?.port ?? '') ||
				user.value !== (saved.node?.username || '') ||
				tls.box.checked !== !!saved.node?.tls || password.value !== '' ||
				(!clear.label.hidden && clear.box.checked) || !!url.value);
			return (mode==='tailscale'&&tailSelect.value!==(saved.primaryId||''))||profiles.dirty() || policy.dirty() || exits.dirty() || !sameMACs() || mode !== saved.mode || !!mac.value ||
				(mode === 'mihomo' && !!raw.value) || (subMode() && exits.feedDirty()) || manualChanged ||
				udp.value !== saved.udp || dns.value !== saved.dns || iface.value !== defaultDevice() ||
				protect.box.checked !== !!saved.protect;
		}
		function updateDraft() {
			const dirty = isDirty();
			profiles.sync();policy.sync();exits.sync();matcher.sync();diagnose.sync();
			shell?.sync(dirty);
			pending.hidden = reset.hidden = !dirty;
			reset.disabled = busy || readonly;
			const selectedMode = mode==='tailscale'?tailNodes().find(n=>n.id===tailSelect.value)?.name||'Tailscale':subMode() ? selectedSubscription()?.name || saved.subscription && saved.node?.name || '订阅' : mode === 'mihomo' && nodes.length && pick.value && nodes[Number(pick.value)]
				? nodes[Number(pick.value)].name : modeLabel[mode];
			brief.textContent = selected.size ? '已选 ' + selected.size + ' 台 · ' + (devices().some(d=>profiles.get(d.mac))?'按设备分流':policy.value().mode==='rule'?'规则代理':'全局代理')+' · '+selectedMode : '请选择需要代理的设备';
			stack.classList.toggle('pp-saved-node',!!savedNode && editor.hidden && mode === 'mihomo');
		}
		settings.addEventListener('input', e => {
			clearInvalid(e.target);
			if (!busy && e.target !== search && e.target !== scope) error.hidden = true;
			updateDraft();
		});
		settings.addEventListener('change',updateDraft);
		function updateTransport() {
			const node = subMode() ? selectedSubscription() || (saved.subscription ? saved.node : null) : nodes.length && pick.value !== '' ? nodes[Number(pick.value)] : savedNode;
			const usesMain = !selected.size || devices().some(d=>!profiles.network(d.mac).paused &&
				!exits.assigned(d.mac) && !profiles.hasUdp(d.mac));
			const noUDP = usesMain && (mode === 'http' || ((mode === 'mihomo' || subMode()) &&
				(node?.type === 'http' || node?.type === 'ssh' || node?.udp === false)));
			udp.options[1].disabled = noUDP;
			udp.options[2].disabled = protect.box.checked;
			udp.value = (protect.box.checked && requestedUDP === 'direct') ||
				(noUDP && requestedUDP === 'proxy') ? 'block' : requestedUDP;
			udpHint.textContent = udp.value === 'proxy'
				? '需要节点和固件支持 UDP 转发。' + (status.tproxy ? '' : '当前未检测到 TProxy 模块，应用前将再次检查。')
				: udp.value === 'direct' ? '包括 QUIC 在内的公网 UDP 会直接出网。'
				: (noUDP ? '当前代理不支持 UDP。' : '') + '支持回退的应用会改用 TCP。部分游戏和通话可能不可用。';
			dnsHint.textContent = dns.value === 'proxy'
				? (policy.localDns()?'大陆域名使用系统 DNS，其余经节点访问 Cloudflare DoH。':'经节点访问 Cloudflare DoH。')+'节点域名及 .lan 等本地名称使用系统解析。'
				: '保留 53 端口的原有路径，域名查询可能直连。';
			updateDraft();
		}
		udp.onchange = () => { requestedUDP = udp.value; updateTransport(); };
		dns.onchange = protect.box.onchange = updateTransport;
		iface.onchange = updateDraft;
		function changeMode(key) {
			if (mode !== key) {
				error.hidden = true;
				for (const ctl of [password,url,exits.url]) ctl.dispatchEvent(new Event('pp-reset'));
			}
			mode = key;
			for (const b of tabs.children) b.setAttribute('aria-pressed',String(b.dataset.mode === key));
			manual.hidden = key === 'mihomo' || subMode() || key==='tailscale';
			tailPanel.hidden=key!=='tailscale';
			imported.hidden = key !== 'mihomo';
			subPanel.hidden=!subMode();
			stack.classList.toggle('is-subscription',subMode());exits.onMode();
			port.placeholder = key === 'http' ? '8080' : '1080';
			clear.label.hidden = saved.mode !== key || !saved.node?.hasPassword;
			credentialNote.hidden = clear.label.hidden;
			password.placeholder = clear.label.hidden ? '选填' : '留空保留原密码';
			updateTransport();
		}

		function showStatus(s) {
			status = s;
			const active = s.state === 'running';
			state.textContent = active ? '运行中' : s.state === 'starting' ? '正在启动' :
				s.state === 'stopped' ? '已停用' : '代理异常';
			state.dataset.state = active ? 'ok' : s.error ? 'warn' : 'off';
			coreState.textContent = 'v'+(s.version||'1.8.1')+' · '+(s.core?'Mihomo':'缺少内核');
			coreState.title = 'Rust 后端 '+ (s.version||'');
			tracker.update(saved,s,inventory);exits.status(s);
			repairNote.hidden=!s.lastRepair;
			repairNote.textContent=s.lastRepair?'上次自动恢复规则 · '+new Date(s.lastRepair*1000).toLocaleString('zh-CN'):'';
			coreNote.hidden = !!s.core && !s.error && !readonly;
			coreNote.textContent = s.error || (!s.core ? '请先安装兼容的 Mihomo 内核。可先保存设置，安装后再启用。' :
				readonly ? '当前账号只有查看权限。' : '');
			stop.hidden = !saved.enabled && !active && !s.protected;
			stop.disabled = busy || readonly || exits.wait();
			draft.hidden = !stop.hidden;
			draft.disabled = busy || readonly || exits.wait() || tail.busy();
			const actionText = busy ? '正在应用…' : saved.enabled ? '保存并应用' : '保存并启用';
			if (enable.textContent !== actionText || !enable.querySelector('svg'))
				enable.replaceChildren(icon(busy ? 'loader' : 'check'), actionText);
			enable.setAttribute('aria-busy',String(busy));
			enable.disabled = busy || readonly || !s.core || exits.wait() || tail.busy();
			updateDraft();
		}
		function resetFields() {
			fileToken++;
			selected = new Set(saved.macs);
			for (const ctl of settings.querySelectorAll('[aria-invalid]')) clearInvalid(ctl);
			search.value = mac.value = url.value = password.value = raw.value = macError.textContent = '';
			manualDevice.open = paste.open = false;
			scope.value = 'all';

			const manualNode = ['http','socks5'].includes(saved.mode) ? saved.node : null;
			savedNode = saved.mode === 'mihomo' ? saved.node : null;
			currentName.textContent = savedNode?.name || '';
			currentType.textContent = savedNode ? '已保存 · ' + savedNode.type.toUpperCase() : '';
			server.value = manualNode?.server ?? '';
			port.value = manualNode?.port ?? '';
			user.value = manualNode?.username ?? '';
			tls.box.checked = !!manualNode?.tls;
			clear.box.checked = false;
			requestedUDP = udp.value = saved.udp;
			dns.value = saved.dns;
			syncTailOptions(saved.mode==='tailscale'?saved.primaryId:'');previousTail=tailSelect.value;
			profiles.reset(saved.profiles);policy.reset(saved.routing);
			protect.box.checked = !!saved.protect;
			syncInterfaces(defaultDevice());
			mode = saved.mode;
			exits.reset(saved);
			discardImport();
			changeMode(saved.mode);
			for (const ctl of [search,filterNodes,url,password]) ctl.dispatchEvent(new Event('pp-reset'));
			renderDevices();
		}
		function notice(msg, bad = false) {
			message.textContent = msg;
			error.hidden = false;
			error.dataset.error = bad ? 'yes' : 'no';
		}
		function payload(enabled) {
			if (enabled && !selected.size && !mac.value.trim()) {
				shell.visit('devices');
				throw new Error('请先勾选一台设备或手动添加 MAC。');
			}
			const next = { enabled, revision: saved.revision, mode, macs: [...selected],profiles:profiles.value(),routing:policy.value(),egress:exits.validate(),
				device: iface.value, udp: udp.value, dns: dns.value, protect: protect.box.checked };
			if (mac.value.trim()) {
				shell.visit('devices');manualDevice.open = true;
				mac.focus();
				throw new Error('请点击「添加」确认手动填写的 MAC，或清空该输入框。');
			}
			if(mode==='tailscale'){
				if(!tailSelect.value){shell.visit('tailscale');throw new Error('请添加并选择一个 Tailscale 主出口。');}
				next.primaryId=tailSelect.value;
			}else if (subMode()) {
				next.selection=exits.selection();
			} else if (mode === 'mihomo') {
				if (raw.value.trim() && !nodes.length) {
					try { parse(); } catch (e) { shell.visit('nodes');invalid(raw,e.message); throw e; }
					if (nodes.length > 1) { shell.visit('nodes');pick.focus(); throw new Error('解析到多个节点，请选择节点后再次保存。'); }
				}
				if (nodes.length && pick.value === '') {
					shell.visit('nodes');filterNodes.focus();
					throw new Error('请清空节点筛选或选择一个匹配节点。');
				}
				if (nodes.length) next.node = nodes[Number(pick.value)];
				if (!next.node && !savedNode) {
					shell.visit('nodes');invalid(raw,'请先粘贴配置或选择文件。');
					throw new Error('请先粘贴 Mihomo 配置或选择文件。');
				}
				next.udp = udp.value;
			} else {
				if (url.value.trim()) {
					shell.visit('nodes');paste.open = true;
					url.focus();
					throw new Error('请先点击「填入」使用代理链接，或清空链接。');
				}
				if (!server.value.trim() || /[\s/?#]/.test(server.value.trim()) || server.value.includes('://')) {
					shell.visit('nodes');invalid(server,'请输入 IP 或域名，不含协议和路径。');
					throw new Error('请检查代理服务器地址。');
				}
				if (!port.value || !port.checkValidity() || !/^[0-9]+$/.test(port.value)) {
					shell.visit('nodes');invalid(port,'范围为 1–65535');
					throw new Error('请填写有效的代理端口。');
				}
				if (clear.box.checked && password.value && !clear.label.hidden) throw new Error('请取消清除密码后再输入新密码。');
				next.node = { server:server.value.trim().replace(/^\[|\]$/g,''), port:Number(port.value),
					username:user.value, password:password.value, tls:tls.box.checked };
				next.keepPassword = !!(mode === saved.mode && saved.node?.hasPassword && !clear.box.checked && !password.value);
			}
			return next;
		}
		async function syncGroups(){
			if(busy||readonly||exits.wait()||isDirty())throw new Error('请先保存或还原草稿，再同步分组。');
			const result=await call('sync')();
			if(!result.ok)throw new Error(result.error||'同步失败，已保留原成员。');
			await reloadSaved();
			notice('已更新 '+result.changed+' 个分组'+(result.held?.length?'，另有 '+result.held.length+' 个分组候选不足，沿用原成员。':'。'));
		}
		async function reloadSaved(allowDraft=false){
			const before=saved.revision;
			const data=await outlets.load(await getSettings());
			if(!data.config||data.catalogError||busy||exits.wait()||before!==saved.revision||root.querySelector('dialog[open]'))return;
			const draft=isDirty(),auto=data.status.dynamic;
			if(draft&&(!allowDraft||!auto?.ok||!auto.changed||auto.from!==before||auto.revision!==data.config.revision))return;
			if(!draft&&!exits.feedDirty()){
				exits.catalogs(data.catalogs);feedEvent=data.status.feedEvent;
			}
			saved=data.config;status=data.status;
			if(draft)exits.adopt(saved);else resetFields();
			showStatus(status);
		}
		async function apply(action) {
			if (busy || readonly) return;
			try {
				fileToken++;
				const keepDraft = action === 'disable' && isDirty();
				const request = action === 'disable' ? null : payload(action === 'enable');
				busy = true;
				settings.disabled = true;
				advanced.querySelectorAll('select, input').forEach(s => s.disabled = true);
				showStatus(status);
				error.hidden = true;
				const result = request ? await saveSettings(JSON.stringify(request)) : await disableService();
				if (!result.ok) throw new Error(result.error || '操作失败，请检查路由器状态。');
				saved = result.config;
				status = result.status;
				if (!keepDraft) resetFields();
				if(action==='enable')shell.visit('home');
				notice(action === 'disable' ? '代理已停用，设备恢复原网络。' : saved.enabled ?
					({hot:'已热更新设置。新连接使用新的出口与规则。',unchanged:'当前设置已生效，无需重启服务。'}[result.applied]||'已应用设置。请在手机上打开新网页，再查看「连接日志」。') : '设置已保存，代理尚未启用。', false);
			} catch (e) {
				notice(e.message || '保存失败，请刷新页面确认状态。', true);
			} finally {
				busy = false;
				settings.disabled = readonly;
				advanced.querySelectorAll('select, input').forEach(s => s.disabled = readonly);
				showStatus(status);
			}
		}
		for (const [control, glyph] of [
			[search,'search'],[scope,'filter'],[mac,'at'],[server,'globe'],[port,'hash'],
			[user,'user'],[password,'lock'],[url,'link'],[filterNodes,'search'],[pick,'node'],
			[iface,'lan'],[udp,null],[dns,null]
		]) styleControl(control, glyph);
		const traffic=flow.create({el,icon,button,clients:()=>saved.macs.map(mac=>({...(inventory.devices?.find(d=>d.mac===mac)||{mac}),name:saved.profiles?.[mac]?.alias||inventory.devices?.find(d=>d.mac===mac)?.name})),visit:(key,mac)=>shell.visit(key,mac)});
		shell=admin.create({traffic,profiles,diagnose,tail,root,state,coreState,stop,logCount,tracker,left,right,settings,stack,advanced,policy,exits,
			coreNote,footer,actions,error,el,button,describe,icon,readonly,
			saved:()=>saved,status:()=>status,busy:()=>busy,enable:()=>apply('enable'),
			extra:n=>actions.querySelector('.pp-controls').prepend(n),clients:()=>[...(inventory.devices||[]),...[...selected].filter(mac=>!inventory.devices?.some(d=>d.mac===mac)).map(mac=>({mac}))].map(named),
			findDevice:addr=>{scope.value='all';search.value=addr;renderDevices();}
		});
		shell.visit('home');
		resetFields();
		showStatus(status);
		tracker.refresh();
		if (!importReady) notice('本地 Rust 解析器加载失败，请刷新页面。仍可勾选现有设备并手动填写代理。', true);
		if (readonly) advanced.querySelectorAll('select, input').forEach(s => s.disabled = true);
		let refreshTick=0;
		poll.add(async () => {
			if (busy || !root.isConnected || document.hidden) return;
			const before = saved.revision;
			try {
				const s = await getStatus();
				await tail.poll();
				if(!busy&&before===saved.revision&&!exits.wait()&&!root.querySelector('dialog[open]')){
					if(s.revision!=null&&s.revision!==saved.revision){
						if(!isDirty()||s.dynamic?.from===before&&s.dynamic?.revision===s.revision&&s.dynamic?.changed){
							await reloadSaved(true);return;
						}
						notice('其他会话已保存新配置。当前草稿已保留，请在刷新前核对更改。',true);
					}else if(s.feedEvent!==feedEvent&&!isDirty()){
						const data=await outlets.load(await getSettings());
						if(!data.catalogError&&!busy&&!exits.wait()&&!isDirty()&&before===saved.revision&&
							!root.querySelector('dialog[open]')&&data.status.feedEvent===s.feedEvent){
							exits.catalogs(data.catalogs);feedEvent=s.feedEvent;
						}
					}
				}
				if(++refreshTick%(root.dataset.view==='devices'?3:6)===0 && !busy){
					const fresh=await L.resolveDefault(getDevices(),null);
					if(fresh?.devices&&!busy&&saved.revision===before){
						const changed=JSON.stringify(fresh.devices)!==JSON.stringify(inventory.devices);
						inventory=fresh;
						if(changed)renderDevices();
					}
				}
				if (!busy && saved.revision === before) {showStatus(s);if(root.dataset.view==='traffic')await traffic.refresh();else await tracker.refresh();}
			} catch { state.textContent = '无法获取运行状态'; state.dataset.state = 'warn'; }
		}, 3);
		return shell.host;
	}
});
