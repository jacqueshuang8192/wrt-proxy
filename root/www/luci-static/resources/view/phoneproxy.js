'use strict';
'require view';
'require rpc';
'require poll';
'require phoneproxy.importer as importer';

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
		const label = control.id === 'pp-url' ? '代理链接' : '密码';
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
	if (id) document.getElementById(id)?.remove();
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

const modeLabel = { mihomo: 'Mihomo', socks5: 'SOCKS5', http: 'HTTP' };

return view.extend({
	handleSave: null, handleSaveApply: null, handleReset: null,

	load() {
		return Promise.all([
			getSettings(),
			L.resolveDefault(getDevices(), { devices: [], failed: true }),
			L.resolveDefault(importer.prepare().then(() => true), false)
		]);
	},

	render([first, inventory, importReady]) {
		if (!first.config)
			return el('p', 'alert-message error', first.error || '无法读取手机代理配置。请检查 rpcd。');

		const root = el('div', 'pp');
		const readonly = !L.hasViewPermission();
		let saved = first.config, status = first.status, busy = false;
		let selected = new Set(saved.macs);
		let mode = saved.mode, nodes = [], savedNode = null;
		const state = el('span', 'pp-state');
		const coreState = el('span', 'pp-core');
		const stop = button([icon('power'), '停用代理'], 'pp-stop', () => apply('disable'));
		const header = el('header','pp-header',[
			el('div','pp-title',[el('h2','','手机代理'), state]),
			el('div','pp-row',[coreState,stop])
		]);
		const error = el('div', 'pp-notice');
		const message = el('span', '');
		error.append(message,describe(button(icon('close'),'pp-icon-button',() => error.hidden=true),'关闭提示'));
		error.setAttribute('role','status');
		error.hidden = true;
		const coreNote = el('div','pp-warning');
		const endpoint = el('strong','pp-endpoint');
		const protocol = el('span','pp-route-detail');
		const lockState = el('span','pp-lock-state',[icon('lock'),'断线保护']);
		const stats = el('dl','pp-stats');
		const numbers = {};
		for (const [id, label] of [['devices','生效设备'],['tcp','TCP 连接'],['udp','UDP 转发'],['block','UDP 拦截'],['dns','DNS 查询']]) {
			numbers[id] = el('dd','', '0');
			stats.append(el('div','pp-stat',[el('dt','',label), numbers[id]]));
		}
		const banner = el('section','pp-bar',[
			el('div','pp-endpoint-box',[el('div','pp-route-label',[icon('route'), '当前出口',lockState]),endpoint,protocol]),
			stats
		]);
		banner.setAttribute('aria-label','当前运行情况');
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
		const title = el('div','pp-heading',[el('h3','','选择设备'),chosen,refresh]);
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
		left.append(title,toolbar,list,manualDevice);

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
				const terms = [d.name,d.ip,d.mac,d.ssid,d.mac.replaceAll(':',''),d.mac.replaceAll(':','-')];
				if (query && !terms.join(' ').toLowerCase().includes(query)) continue;
				const box = E('input',{type:'checkbox'});
				box.checked = selected.has(d.mac);
				const label = d.name || d.ip || '手动添加的设备';
				const identity = el('div','pp-identity',[
					el('strong','',label),
					el('span','pp-address',(d.name && d.ip ? d.ip + ' · ' : '') + d.mac)
				]);
				const kind = d.wifi ? (d.ssid || 'Wi-Fi') : d.manual ? '未检测到' : '局域网';
				const glyph = el('span','pp-glyph',icon(d.wifi ? 'wifi' : d.manual ? 'offline' : 'lan'));
				const row = el('label','pp-client',[glyph,identity,el('span','pp-kind',kind),box,el('span','pp-tick',icon('check'))]);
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
					if (!box.checked && (scope.value === 'selected' || d.manual)) renderDevices();
					updateDraft();
				};
				list.append(row);
			}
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
		for (const [key, label] of [['mihomo','Mihomo'], ['socks5','SOCKS5'], ['http','HTTP']]) {
			const tab = button(label, 'pp-tab', () => changeMode(key));
			tab.dataset.mode = key;
			tabs.append(tab);
		}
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
		right.append(el('div','pp-heading',[el('h3','','代理设置')]),tabs,imported,manual);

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
		const netBrief = el('span','pp-net-brief');
		const netPreview = el('span','pp-preview');
		const netLabels = ['入站设备','断线保护','UDP 处理','DNS 处理'];
		const netValues = netLabels.map(label => {
			const value = el('strong','');
			netPreview.append(el('span','pp-overview-cell',[el('span','pp-muted',label),value]));
			return value;
		});
		const advanced = disclosure(el('span','pp-network-label',[icon('settings'),'网络选项',netBrief]),'pp-advanced',[
			el('div','pp-network',[field('入站设备',iface),el('div','',[field('UDP 处理',udp),udpHint]),
				el('div','',[field('DNS 处理',dns),dnsHint])]),protection]);
		advanced.querySelector('summary').append(netPreview);
		stack.append(advanced);
		const brief = el('div','pp-brief');
		const enable = button('保存并启用','pp-primary',() => apply('enable'));
		const draft = button([icon('save'),'仅保存'],'pp-secondary',() => apply('draft'));
		const reset = button([icon('undo'),'还原'],'pp-link',() => { resetFields(); error.hidden=true; });
		const pending = el('span','pp-pending','未保存');
		const footer = el('div','pp-footer',[error,el('div','pp-actions',[
			el('div','pp-summary',[pending,brief]),el('div','pp-controls',[reset,draft,enable])
		])]);
		function isDirty() {
			const manualChanged = mode !== 'mihomo' && (
				server.value !== (saved.node?.server || '') ||
				port.value !== String(saved.node?.port ?? '') ||
				user.value !== (saved.node?.username || '') ||
				tls.box.checked !== !!saved.node?.tls || password.value !== '' ||
				(!clear.label.hidden && clear.box.checked) || !!url.value);
			return !sameMACs() || mode !== saved.mode || !!mac.value ||
				(mode === 'mihomo' && !!raw.value) || manualChanged ||
				udp.value !== saved.udp || dns.value !== saved.dns || iface.value !== defaultDevice() ||
				protect.box.checked !== !!saved.protect;
		}
		function updateDraft() {
			const dirty = isDirty();
			pending.hidden = reset.hidden = !dirty;
			reset.disabled = busy || readonly;
			const selectedMode = mode === 'mihomo' && nodes.length && pick.value && nodes[Number(pick.value)]
				? nodes[Number(pick.value)].name : modeLabel[mode];
			brief.textContent = selected.size ? '已选 ' + selected.size + ' 台 · ' + selectedMode : '请选择需要代理的设备';
			stack.classList.toggle('pp-saved-node',!!savedNode && editor.hidden && mode === 'mihomo');
			netValues[0].textContent = iface.value;
			netValues[1].textContent = protect.box.checked ? '已开启' : '未开启';
			netValues[2].textContent = udp.selectedOptions[0].text;
			netValues[3].textContent = dns.selectedOptions[0].text;
			netBrief.textContent = [iface.value,
				{block:'阻止 UDP',direct:'UDP 直连',proxy:'UDP 转发'}[udp.value],
				dns.value === 'proxy' ? '代理 DNS' : '原有 DNS',protect.box.checked ? '断线保护' : ''
			].filter(Boolean).join(' · ');
		}
		settings.addEventListener('input', e => {
			clearInvalid(e.target);
			if (!busy && e.target !== search && e.target !== scope) error.hidden = true;
			updateDraft();
		});
		settings.addEventListener('change',updateDraft);
		function updateTransport() {
			const node = nodes.length && pick.value !== '' ? nodes[Number(pick.value)] : savedNode;
			const noUDP = mode === 'http' || (mode === 'mihomo' &&
				(node?.type === 'http' || node?.type === 'ssh' || node?.udp === false));
			udp.options[1].disabled = noUDP;
			udp.options[2].disabled = protect.box.checked;
			udp.value = (protect.box.checked && requestedUDP === 'direct') ||
				(noUDP && requestedUDP === 'proxy') ? 'block' : requestedUDP;
			udpHint.textContent = udp.value === 'proxy'
				? '需要节点和固件支持 UDP 转发。' + (status.tproxy ? '' : '当前未检测到 TProxy 模块，应用前将再次检查。')
				: udp.value === 'direct' ? '包括 QUIC 在内的公网 UDP 会直接出网。'
				: (noUDP ? '当前代理不支持 UDP。' : '') + '支持回退的应用会改用 TCP。部分游戏和通话可能不可用。';
			dnsHint.textContent = dns.value === 'proxy'
				? '经节点访问 Cloudflare DoH。节点域名及 .lan 等本地名称使用系统解析。'
				: '保留 53 端口的原有路径，域名查询可能直连。';
			updateDraft();
		}
		udp.onchange = () => { requestedUDP = udp.value; updateTransport(); };
		dns.onchange = protect.box.onchange = updateTransport;
		iface.onchange = updateDraft;
		function changeMode(key) {
			if (mode !== key) {
				error.hidden = true;
				for (const ctl of [password,url]) ctl.dispatchEvent(new Event('pp-reset'));
			}
			mode = key;
			for (const b of tabs.children) b.setAttribute('aria-pressed',String(b.dataset.mode === key));
			manual.hidden = key === 'mihomo';
			imported.hidden = !manual.hidden;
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
			lockState.hidden = !s.protected;
			coreState.textContent = s.core ? 'Mihomo 已就绪' : '未安装 Mihomo';
			coreState.title = s.backend === 'rust' ? 'Rust 后端 ' + s.version : '';
			const label = saved.mode === 'mihomo' ? saved.node?.name : saved.node?.server;
			endpoint.textContent = active ? (label || modeLabel[saved.mode]) :
				s.protected ? '已阻止公网直连' : s.state === 'starting' ? '正在加载节点' : '原有网络';
			endpoint.title = endpoint.textContent;
			protocol.textContent = active ? (saved.node?.type || saved.mode).toUpperCase() + ' · ' + saved.device :
				s.protected ? '服务恢复后继续代理' : '启用后仅代理所选设备';
			numbers.devices.textContent = active ? saved.macs.length : '0';
			for (const key of ['tcp','udp','block','dns']) {
				const count = Number(s.counts?.[key] ?? 0);
				const exact = count.toLocaleString('zh-CN');
				const compact = count.toLocaleString('zh-CN',{ notation:'compact', maximumFractionDigits:1 });
				numbers[key].title = active ? exact : '';
				numbers[key].textContent = active ? (count >= 10000 ? compact : exact) : '—';
			}
			coreNote.hidden = !!s.core && !s.error && !readonly;
			coreNote.textContent = s.error || (!s.core ? '请先安装兼容的 Mihomo 内核。可先保存设置，安装后再启用。' :
				readonly ? '当前账号只有查看权限。' : '');
			stop.hidden = !saved.enabled && !active && !s.protected;
			stop.disabled = busy || readonly;
			draft.hidden = !stop.hidden;
			draft.disabled = busy || readonly;
			const actionText = busy ? '正在应用…' : saved.enabled ? '保存并应用' : '保存并启用';
			if (enable.textContent !== actionText || !enable.querySelector('svg'))
				enable.replaceChildren(icon(busy ? 'loader' : 'check'), actionText);
			enable.setAttribute('aria-busy',String(busy));
			enable.disabled = busy || readonly || !s.core;
			updateDraft();
		}
		function resetFields() {
			fileToken++;
			selected = new Set(saved.macs);
			for (const ctl of settings.querySelectorAll('[aria-invalid]')) clearInvalid(ctl);
			search.value = mac.value = url.value = password.value = raw.value = macError.textContent = '';
			manualDevice.open = paste.open = false;
			scope.value = 'all';
			const manualNode = saved.mode !== 'mihomo' ? saved.node : null;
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
			protect.box.checked = !!saved.protect;
			syncInterfaces(defaultDevice());
			mode = saved.mode;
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
				left.scrollIntoView({block:'center'});
				throw new Error('请先勾选一台设备或手动添加 MAC。');
			}
			const next = { enabled, revision: saved.revision, mode, macs: [...selected],
				device: iface.value, udp: udp.value, dns: dns.value, protect: protect.box.checked };
			if (mac.value.trim()) {
				manualDevice.open = true;
				mac.focus();
				throw new Error('请点击「添加」确认手动填写的 MAC，或清空该输入框。');
			}
			if (mode === 'mihomo') {
				if (raw.value.trim() && !nodes.length) {
					try { parse(); } catch (e) { invalid(raw,e.message); throw e; }
					if (nodes.length > 1) { pick.focus(); throw new Error('解析到多个节点，请选择节点后再次保存。'); }
				}
				if (nodes.length && pick.value === '') {
					filterNodes.focus();
					throw new Error('请清空节点筛选或选择一个匹配节点。');
				}
				if (nodes.length) next.node = nodes[Number(pick.value)];
				if (!next.node && !savedNode) {
					invalid(raw,'请先粘贴配置或选择文件。');
					throw new Error('请先粘贴 Mihomo 配置或选择文件。');
				}
				next.udp = udp.value;
			} else {
				if (url.value.trim()) {
					paste.open = true;
					url.focus();
					throw new Error('请先点击「填入」使用代理链接，或清空链接。');
				}
				if (!server.value.trim() || /[\s/?#]/.test(server.value.trim()) || server.value.includes('://')) {
					invalid(server,'请输入 IP 或域名，不含协议和路径。');
					throw new Error('请检查代理服务器地址。');
				}
				if (!port.value || !port.checkValidity() || !/^[0-9]+$/.test(port.value)) {
					invalid(port,'范围为 1–65535');
					throw new Error('请填写有效的代理端口。');
				}
				if (clear.box.checked && password.value && !clear.label.hidden) throw new Error('请取消清除密码后再输入新密码。');
				next.node = { server:server.value.trim().replace(/^\[|\]$/g,''), port:Number(port.value),
					username:user.value, password:password.value, tls:tls.box.checked };
				next.keepPassword = !!(mode === saved.mode && saved.node?.hasPassword && !clear.box.checked && !password.value);
			}
			return next;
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
				notice(action === 'disable' ? '代理已停用，设备恢复原网络。' : saved.enabled ?
					'设置已生效。请在手机上重新打开应用，确认 TCP 连接数增加。' : '设置已保存，代理尚未启用。', false);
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
		root.append(E('link',{rel:'stylesheet',href:L.resource('phoneproxy/style.css') + '?v=1.2.0'}),
			header, banner, coreNote, settings, footer);
		resetFields();
		showStatus(status);
		if (!importReady) notice('本地 Rust 解析器加载失败，请刷新页面。仍可勾选现有设备并手动填写代理。', true);
		if (readonly) advanced.querySelectorAll('select, input').forEach(s => s.disabled = true);
		poll.add(async () => {
			if (busy || !root.isConnected) return;
			const before = saved.revision;
			try {
				const s = await getStatus();
				if (!busy && saved.revision === before) showStatus(s);
			} catch { state.textContent = '无法获取运行状态'; state.dataset.state = 'warn'; }
		}, 5);
		return root;
	}
});
