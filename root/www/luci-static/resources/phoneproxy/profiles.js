'use strict';
'require baseclass';

// The MAC, not the current IP address or display name, owns the profile.
const copy=v=>JSON.parse(JSON.stringify(v));
const profile=p=>({alias:p?.alias||'',paused:!!p?.paused,udp:p?.udp||null,dns:p?.dns||null,routing:p?.routing||null});
const label=d=>d.name||d.ip||d.mac;
const modeText=mode=>mode==='rule'?'规则代理':'全局代理';

return baseclass.extend({
	create(h,initial){
		const {el,icon,button,select,input,field,makeToggle,styleControl,describe}=h;
		let values={},baseline='',mac='',signature='';
		const section=el('section','pp-profiles');
		const menu=el('div','pp-profile-menu');
		const count=el('span','pp-count');
		const panel=el('div','pp-section pp-profile-panel');
		const sidebar=el('div','pp-section pp-profile-list',[
			el('div','pp-section-head',[el('h3','','已选设备'),count]),menu,
			button(['管理设备',icon('chevron')],'pp-link',()=>h.visit('devices'))]);
		const empty=el('div','pp-empty',[icon('devices'),el('strong','','还没有选择设备'),button('选择设备','pp-secondary',()=>h.visit('devices'))]);
		const title=el('h3','');
		const identity=el('span','pp-muted');
		const pause=makeToggle('暂停代理',false);
		pause.box.id='pp-profile-pause';
		const warning=el('p','pp-profile-warning','保存后，这台设备将恢复普通上网，断线保护也会暂停。原来的分流与出口配置会保留。');
		const alias=input('profile-alias','填写设备备注');alias.maxLength=40;
		const mode=select('profile-mode',[['','跟随公共规则'],['rule','独立规则代理'],['global','独立全局代理']],'');
		const dns=select('profile-dns',[['','跟随网络设置'],['router','沿用原有 DNS'],['proxy','通过代理查询 DNS']],'');
		const udp=select('profile-udp',[['','跟随网络设置'],['block','阻止公网 UDP'],['proxy','转发 UDP'],['direct','允许 UDP 直连']],'');
		const outlet=select('profile-outlet',[],'');
		const info=el('p','pp-muted');
		const rules=button([icon('route'),'编辑独立规则'],'pp-secondary',()=>h.visit('routing',mac));
		const apps=button([icon('apps'),'应用分流'],'pp-secondary',()=>h.visit('apps',mac));
		const test=button([icon('pulse'),'网络诊断'],'pp-link',()=>h.visit('diagnose',mac));
		const from=describe(select('profile-copy',[],''),'复制来源');
		const include=makeToggle('同时复制出口',false,true);
		const duplicate=button([icon('copy'),'复制策略'],'pp-secondary',()=>{
			const other=from.value;
			if(!other||other===mac||!h.list().some(d=>d.mac===other))return;
			const p=profile(values[mac]),source=profile(values[other]);
			values[mac]={...p,udp:source.udp,dns:source.dns,routing:copy(source.routing)};
			if(include.box.checked)h.assign(mac,h.assigned(other));
			resetEditor();h.changed();h.notice('已复制分流、UDP 和 DNS'+(include.box.checked?'及出口':'')+'，保存后生效。');
		});
		const copyPanel=el('div','pp-profile-copy',[el('h3','','从其他设备复制'),el('div','pp-row',[from,duplicate]),include.label]);
		const restore=button('恢复跟随','pp-link',()=>{
			const p=profile(values[mac]);
			values[mac]=profile({alias:p.alias,paused:p.paused});
			h.assign(mac,'');resetEditor();h.changed();
		});
		panel.append(el('div','pp-section-head',[el('div','pp-condition',[title,identity]),pause.label]),warning,
			el('div','pp-profile-grid',[field('设备备注',alias),field('默认出口',outlet),field('分流模式',mode),field('DNS 处理',dns),field('UDP 处理',udp),
				el('div','pp-profile-tools',[rules,apps])]),info,
			el('div','pp-section-head',[test,restore]),copyPanel);
		section.append(sidebar,panel,empty);
		for(const c of [alias,mode,dns,udp,outlet,from])styleControl(c,c===alias?'edit':null);
		function value(){
			const out={};
			for(const d of h.list()){
				const p=profile(values[d.mac]);
				if(p.alias||p.paused||p.dns||p.udp||p.routing)out[d.mac]=copy(p);
			}
			return out;
		}
		function network(key){
			const p=values[key];
			return {paused:!!p?.paused,udp:p?.udp||h.udp(),dns:p?.dns||h.dns()};
		}
		function resetEditor(){
			const p=profile(values[mac]);
			alias.value=p.alias;
			pause.box.checked=p.paused;
			mode.value=p.routing?.mode||'';
			dns.value=p.dns||'';udp.value=p.udp||'';
			signature='';sync();
		}
		function choose(key){
			if(h.list().some(d=>d.mac===key))mac=key;
			include.box.checked=false;from.value='';duplicate.disabled=true;
			resetEditor();
		}
		function sync(){
			const list=h.list();
			if(!list.some(d=>d.mac===mac)){
				if(mac!== (list[0]?.mac||'')){mac=list[0]?.mac||'';resetEditor();return;}
			}
			const p=profile(values[mac]);
			const sig=JSON.stringify([mac,list.map(d=>[d.mac,d.name,d.ip,values[d.mac]?.paused,values[d.mac]?.alias,values[d.mac]?.routing?.mode]),
				network(mac),h.protected(),h.shared().mode,h.assigned(mac),h.choices(),h.saved()]);
			if(signature===sig)return;
			signature=sig;
			panel.hidden=sidebar.hidden=!mac;empty.hidden=!!mac;
			if(!mac)return;
			const selected=list.find(d=>d.mac===mac);
			title.textContent=p.alias||label(selected);
			identity.textContent=mac+(selected.ip?' · '+selected.ip:'');
			warning.hidden=!p.paused;
			mode.options[0].textContent='跟随公共 · '+modeText(h.shared().mode);
			dns.options[0].textContent='跟随公共 · '+(h.dns()==='proxy'?'代理 DNS':'原有 DNS');
			udp.options[0].textContent='跟随公共 · '+({block:'阻止',direct:'直连',proxy:'代理'}[h.udp()])+' UDP';
			udp.options[3].disabled=h.protected();
			const current=h.assigned(mac);
			outlet.replaceChildren(new Option('跟随默认出口',''));h.addChoices(outlet);outlet.value=current;
			if(current&&!outlet.value)outlet.add(new Option('原出口已不可用',current,true,true));
			info.textContent=(p.routing?'独立规则只作用于本设备。':'使用公共分流。选择独立模式时会复制当前公共规则。')+
				'指定网站或应用的出口优先于默认出口。代理 DNS 的上游和大陆解析选项由全部设备共用。';
			rules.hidden=apps.hidden=p.routing?.mode!=='rule';
			test.hidden=!h.saved().includes(mac);
			count.textContent=list.length+' 台';
			menu.replaceChildren();
			const choices=[new Option('选择来源设备','')];
			for(const d of list){
				const q=values[d.mac],name=q?.alias||label(d);
				const option=button([icon('phone'),el('span','pp-condition',[el('strong','',name),el('span','pp-muted',
					q?.paused?'已暂停':q?.routing?'独立 · '+modeText(q.routing.mode):'跟随公共规则')]),icon('chevron')],
					'pp-profile-item',()=>choose(d.mac));
				option.setAttribute('aria-pressed',String(d.mac===mac));
				option.title=d.mac;menu.append(option);
				if(d.mac!==mac)choices.push(new Option(name+' · '+d.mac.slice(-5),d.mac));
			}
			const picked=from.value;
			copyPanel.hidden=list.length<2;
			from.replaceChildren(...choices);
			if(choices.some(o=>o.value===picked))from.value=picked;
			duplicate.disabled=!from.value;
		}
		function change(){
			const p=profile(values[mac]);
			if(!mac)return;
			p.alias=alias.value;p.paused=pause.box.checked;
			p.udp=udp.value||null;p.dns=dns.value||null;
			if(mode.value){
				p.routing=copy(p.routing||h.shared());
				p.routing.mode=mode.value;
			}else p.routing=null;
			values[mac]=p;signature='';h.changed();
		}
		from.onchange=()=>duplicate.disabled=!from.value;
		alias.oninput=pause.box.onchange=udp.onchange=dns.onchange=mode.onchange=change;
		outlet.onchange=()=>{h.assign(mac,outlet.value);h.changed();};
		function reset(next){
			values=copy(next||{});
			baseline=JSON.stringify(value());
			if(!h.list().some(d=>d.mac===mac))mac=h.list()[0]?.mac||'';
			signature='';
		}
		reset(initial);
		return {section,choose,sync,network,value,dirty:()=>JSON.stringify(value())!==baseline,
			override(key,kind){
				const p=profile(values[key]);p.routing=copy(p.routing||h.shared());p.routing.mode=kind;
				values[key]=p;if(key===mac)mode.value=kind;signature='';
			},
			alias:key=>values[key]?.alias||'',hasUdp:key=>!!values[key]?.udp,get:key=>values[key]?.routing||null,
			set(key,policy){values[key]={...profile(values[key]),routing:policy};if(key===mac)mode.value=policy.mode;signature='';},
			bind(before,after){if(values[before]){values[after]=values[before];delete values[before];}if(mac===before)mac=after;},
			reset(next){reset(next);resetEditor();}};
	}
});
