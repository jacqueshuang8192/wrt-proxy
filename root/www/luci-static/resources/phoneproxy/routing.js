'use strict';
'require baseclass';

// The editor owns a draft only. The Rust backend validates and compiles it
// when LuCI submits the same revision as the device and node settings.
const kinds = [
	['GEOSITE','GeoSite · 域名分类'],['GEOIP','GeoIP · IP 归属'],
	['DOMAIN-SUFFIX','域名后缀'],['DOMAIN','完整域名'],['DOMAIN-KEYWORD','域名关键词'],
	['IP-CIDR','IPv4 网段'],['IP-CIDR6','IPv6 网段'],['DST-PORT','目标端口'],['NETWORK','传输协议']
];
const targets = [['proxy','代理节点'],['direct','直连'],['reject','拒绝']];
const label = (options,value) => options.find(x=>x[0]===value)?.[1] || value;
const examples = {
	'DOMAIN-SUFFIX':['example.com','包含这个域名本身和所有子域名，省略 * 和开头的点。'],
	DOMAIN:['www.example.com','仅匹配这个域名。请省略协议、端口和路径。'],
	'DOMAIN-KEYWORD':['example','匹配域名中出现的关键词。'],
	'IP-CIDR':['203.0.113.0/24','使用网络地址和前缀长度。单个地址使用 /32。'],
	'IP-CIDR6':['2001:db8::/32','使用 IPv6 网络地址。单个地址使用 /128。'],
	'DST-PORT':['443','匹配目标端口，范围为 1–65535。']
};
const popular = {
	GEOSITE:['cn','geolocation-!cn','google','youtube','github','openai','apple','microsoft','telegram','netflix','tiktok','category-ads-all'],
	GEOIP:['CN','HK','TW','MO','US','JP','SG','KR','DE','GB','AU','CA']
};
const names = {
	GEOSITE:{cn:'中国大陆', 'geolocation-!cn':'非中国大陆站点','category-ads-all':'广告与跟踪',google:'Google',apple:'Apple',openai:'OpenAI',github:'GitHub'},
	GEOIP:{CN:'中国大陆',HK:'中国香港',TW:'中国台湾',MO:'中国澳门',US:'美国',JP:'日本',SG:'新加坡',KR:'韩国',DE:'德国',GB:'英国',AU:'澳大利亚',CA:'加拿大',FR:'法国',RU:'俄罗斯',IN:'印度',NL:'荷兰'}
};
const defaults = () => ({mode:'rule',fallback:'proxy',fallbackTarget:'',cnDns:true,items:[
	{kind:'GEOSITE',value:'cn',action:'direct',enabled:true},
	{kind:'GEOIP',value:'CN',action:'direct',enabled:true}
]});
function clone(policy) {
	const source = policy || {...defaults(),mode:'global'};
	return {mode:source.mode,fallback:source.fallback,fallbackTarget:source.fallbackTarget||'',cnDns:source.cnDns,
		items:source.items.map(({kind,value,action,enabled,target})=>({kind,value,action,enabled,target:target||''}))};
}
const groupName = (kind,v) => names[kind]?.[v] ? v+' · '+names[kind][v] : v;

return baseclass.extend({
	create(h,geo,initial) {
		const {el,icon,button,select,describe,input,field,styleControl,makeToggle,root}=h;
		let baseline, draft, hits=[], scopeKey='';
		const section=el('section','pp-routing');
		const scopeText=el('strong','');
		const scopeHint=el('p','pp-muted');
		const manage=button(['管理设备',icon('chevron')],'pp-link',()=>h.visit('devices'));
		const scope=el('div','pp-routing-scope',[icon('devices'),el('div','',[scopeText,scopeHint]),manage]);
		const modes=el('div','pp-route-modes');
		modes.setAttribute('role','group');
		modes.setAttribute('aria-label','代理模式');
		for (const [key,name,detail,glyph] of [
			['rule','规则代理','按下方顺序匹配，首条命中即生效。','route'],
			['global','全局代理','已接管的公网连接全部走代理节点。','globe']
		]) {
			const mode=button([el('span','pp-mode-icon',icon(glyph)),
				el('span','pp-mode-copy',[el('strong','',name),el('span','pp-muted',detail)]),
				el('span','pp-mode-check',icon('check'))],'pp-route-mode',()=>{
				if(draft.mode===key)return;
				draft.mode=key;changed();
			});
			mode.dataset.strategy=key;
			modes.append(mode);
		}
		const info=el('p','pp-muted pp-global-info');
		const count=el('span','pp-count');
		const add=button([icon('plus'),'添加规则'],'pp-primary pp-rule-add',()=>editor(-1));
		const preset=button([icon('undo'),'恢复大陆直连'],'pp-secondary',()=>{
			confirmDialog('恢复大陆直连预设','当前草稿会替换为两条大陆直连规则，其他流量走代理节点。保存前可还原。','使用预设',()=>{
				draft=defaults();changed();
			});
		});
		const list=el('div','pp-rule-list');
		const caption=el('p','pp-muted');
		const tableHead=el('div','pp-rule-row pp-rule-head',
			['顺序','匹配条件','处理方式','命中','启用','操作'].map(name=>el('span','',name)));
		const fallback=select('rule-fallback',targets,'proxy');
		fallback.setAttribute('aria-label','未命中时的处理方式');
		const fallbackTarget=select('rule-fallback-target',[['','跟随设备出口']],'');
		fallbackTarget.setAttribute('aria-label','未命中时的代理出口');
		let optionsKey='';
		const fallbackCount=el('span','pp-muted');
		const last=el('div','pp-rule-default',[icon('route'),el('div','',[el('strong','','未命中时'),fallbackCount]),el('div','pp-default-selects',[fallback,fallbackTarget])]);
		styleControl(fallback,null);styleControl(fallbackTarget,null);
		fallbackTarget.onchange=()=>{draft.fallbackTarget=fallbackTarget.value;changed();};
		fallback.onchange=()=>{draft.fallback=fallback.value;if(fallback.value!=='proxy')draft.fallbackTarget='';changed();};
		const ruleCard=el('section','pp-section pp-rule-card',[
			el('div','pp-section-head',[el('div','pp-row',[el('h3','','分流顺序'),count]),el('div','pp-row pp-rule-actions',[preset,add])]),
			caption,tableHead,list,last
		]);
		const cnDns=makeToggle('大陆域名使用本地 DNS',true);
		cnDns.box.id='pp-cn-dns';
		cnDns.box.onchange=()=>{draft.cnDns=cnDns.box.checked;changed();};
		const cnHint=el('p','pp-muted');
		const dbInfo=el('div','pp-rule-db',[el('div','',[
			el('h3','','地理数据'),el('p','pp-muted',geo?.ready?'随插件内置 · '+geo.date:'缺少数据文件，请重新安装插件。')
		]),...['geosite','geoip'].map(key=>el('div','pp-db-count',[
			el('strong','',key==='geosite'?'GeoSite':'GeoIP'),
			el('span','pp-muted',(geo?.[key]?.length||0).toLocaleString('zh-CN')+' 个分类')
		]))]);
		const transport=el('p','pp-muted');
		const networkLink=button(['网络设置',icon('chevron')],'pp-link',()=>h.visit('network'));
		const foot=el('section','pp-section pp-route-info',[dbInfo,
			el('div','pp-route-dns',[cnDns.label,cnHint]),
			el('div','pp-route-network',[transport,networkLink])
		]);
		section.append(scope,modes,info,ruleCard,foot);
		function hasCn(){
			return draft.mode==='rule'&&draft.items.some(row=>row.enabled&&row.kind==='GEOSITE'&&row.value==='cn'&&row.action==='direct');
		}
		function sync(){
			const signature=JSON.stringify(h.exits.selectionOptions());
			if(optionsKey!==signature){
				optionsKey=signature;
				fallbackTarget.replaceChildren(new Option('跟随设备出口',''));
				h.exits.addChoices(fallbackTarget);
				fallbackTarget.value=draft.fallbackTarget||'';
				for(const node of list.querySelectorAll('[data-exit]'))node.textContent=h.exits.targetName(node.dataset.exit);
			}
			fallbackTarget.parentElement.hidden=draft.fallback!=='proxy';
			const selected=h.selected(),dns=h.dns(),udp=h.udp();
			const key=JSON.stringify([selected,dns,udp,hasCn(),draft.cnDns,draft.mode]);
			if(scopeKey===key)return;
			scopeKey=key;
			scopeText.textContent=selected.length?'仅对已选的 '+selected.length+' 台设备生效':'尚未选择设备';
			scopeHint.textContent=selected.length?selected.slice(0,3).join('、')+(selected.length>3?' 等':''):'请先在设备管理中勾选手机。';
			const udpNote=udp==='proxy'?'UDP 和 TCP 一起分流。':udp==='direct'?'公网 UDP 仍然直连。':'公网 UDP 仍然阻止。';
			info.textContent='全局代理将跳过分流规则，已编辑的规则会保留。'+udpNote+'局域网和路由器管理地址不受影响。';
			transport.textContent='通过 HTTP Host、TLS / QUIC 握手或已接管的 DNS 识别域名。无法识别时按 IP 和后续规则匹配。'+udpNote;
			cnDns.box.disabled=!hasCn()||dns!=='proxy'||h.readonly;
			cnHint.textContent=dns!=='proxy'?'当前沿用原有 DNS。开启代理 DNS 后可单独设置大陆域名。':
				!hasCn()?'启用 GeoSite 的 cn 直连规则后可用。':draft.cnDns?
					'GeoSite 的 cn 分类使用系统 DNS，其余公网域名使用代理 DNS。域名解析与连接分流分别处理。':
					'大陆域名也使用代理 DNS。代理节点不可用时，直连网站可能无法解析。';
		}
		function changed(){
			draw();
			h.changed();
		}
		function dirty(){return JSON.stringify(baseline)!==JSON.stringify(draft);}
		function updateHits(data){
			hits=data||[];
			const current=!dirty()&&draft.mode==='rule';
			let no=0;
			for(const [i,element] of Array.from(list.querySelectorAll('.pp-hit-value')).entries()){
				const enabled=draft.items[i]?.enabled;
				const n=enabled?hits[no++]:null;
				element.textContent=current&&n!=null?Number(n).toLocaleString('zh-CN'):'—';
			}
			fallbackCount.textContent=current&&hits[no]!=null?'本次运行命中 '+hits[no]+' 次':'其余受管连接使用此出口';
		}
		function draw(){
			sync();
			for(const item of modes.children)item.setAttribute('aria-pressed',String(item.dataset.strategy===draft.mode));
			info.hidden=draft.mode==='rule';
			ruleCard.hidden=foot.hidden=!info.hidden;
			count.textContent=draft.items.filter(x=>x.enabled).length+' / '+draft.items.length+' 条启用';
			add.disabled=draft.items.length>=(geo?.maxRules||64);
			fallback.value=draft.fallback;
			fallbackTarget.value=draft.fallbackTarget||'';
			cnDns.box.checked=draft.cnDns;
			caption.textContent=dirty()?'应用修改后，命中次数将重新统计。':'从上到下依次匹配，命中后不再继续。计数从本次启动开始。';
			list.replaceChildren();
			tableHead.hidden=!draft.items.length;
			if(!draft.items.length)list.append(el('p','pp-no-rules','还没有分流规则，所有受管连接将使用下方的默认出口。'));
			for(const [i,item] of draft.items.entries()){
				const toggle=makeToggle('',item.enabled);
				toggle.box.setAttribute('aria-label','启用第 '+(i+1)+' 条规则');
				toggle.box.onchange=()=>{
					if(toggle.box.checked && duplicate(i,item)){
						toggle.box.checked=false;h.notice('已有相同的启用条件。请先停用重复项。',true);return;
					}
					item.enabled=toggle.box.checked;changed();
					list.children[i]?.querySelector('input')?.focus({preventScroll:true});
				};
				const move=step=>{
					const next=i+step;
					if(next<0||next>=draft.items.length)return;
					draft.items.splice(i,1);
					draft.items.splice(next,0,item);changed();
					list.children[next]?.scrollIntoView({block:'nearest'});
				};
				const action=(name,glyph,fn)=>describe(button(icon(glyph),'pp-icon-button',fn),name+'第 '+(i+1)+' 条规则');
				const up=action('上移','arrowUp',()=>move(-1)),down=action('下移','arrowDown',()=>move(1));
				up.disabled=i===0;down.disabled=i===draft.items.length-1;
				const edit=action('编辑','edit',()=>editor(i));
				const remove=action('删除','trash',()=>confirmDialog('删除这条规则？',item.kind+' · '+item.value+'，保存后不再使用。','删除规则',()=>{
					draft.items.splice(i,1);changed();
				}));
				const decision=el('span','pp-rule-badge',item.target?.startsWith('group-')?'代理组':label(targets,item.action));
				decision.dataset.action=item.action;
				const selectedExit=el('span','pp-rule-outlet',h.exits.targetName(item.target));
				selectedExit.dataset.exit=item.target||'';selectedExit.hidden=item.action!=='proxy';
				const details=el('div','pp-condition',[
					el('strong','',groupName(item.kind,item.value)),el('span','pp-muted',label(kinds,item.kind))
				]);
				const row=el('div','pp-rule-row',[el('span','pp-rule-pos',String(i+1)),details,el('div','pp-condition pp-rule-choice',[decision,selectedExit]),
					el('span','pp-rule-hits',[el('span','pp-hit-value','—')]),toggle.label,el('div','pp-rule-ops',[up,down,edit,remove])]);
				row.dataset.enabled=String(item.enabled);
				list.append(row);
			}
			updateHits(hits);
		}
		function duplicate(index,item){
			return draft.items.some((row,i)=>i!==index&&row.enabled&&row.kind===item.kind&&
				row.value.toLowerCase()===item.value.toLowerCase());
		}
		function dialog(title){
			const dialog=E('dialog',{'class':'pp-rebind-dialog pp-route-dialog','aria-labelledby':'pp-route-title'});
			const name=el('h3','',title);name.id='pp-route-title';
			dialog.append(el('div','pp-section-head',[name,describe(button(icon('close'),'pp-icon-button',()=>dialog.close()),'关闭')]));
			root.append(dialog);
			dialog.addEventListener('close',()=>dialog.remove(),{once:true});
			dialog.addEventListener('keydown',e=>{
				if(e.key==='Escape'&&!e.isComposing){e.preventDefault();dialog.close();}
			});
			return dialog;
		}
		function confirmDialog(title,text,ok,fn){
			const d=dialog(title);
			d.append(el('p','pp-muted',text),el('div','pp-row',[
				button('取消','pp-secondary',()=>d.close()),
				button(ok,'pp-primary',()=>{d.close();fn();})
			]));
			d.showModal();
		}
		function editor(index){
			const existing=draft.items[index];
			const d=dialog(existing?'编辑规则':'添加规则');
			const kind=select('rule-kind',kinds,existing?.kind||'DOMAIN-SUFFIX');
			const target=select('rule-target',targets,existing?.action||'proxy');
			const outlet=select('rule-outlet',[['','跟随设备出口']],'');
			h.exits.addChoices(outlet);outlet.value=existing?.target||'';
			const destination=field('指定出口',outlet,'指定节点或代理组时，本条规则优先于设备出口。');
			target.onchange=()=>{destination.hidden=target.value!=='proxy';};target.onchange();
			const enabled=makeToggle('启用规则',existing?.enabled??true);
			const match=el('div','pp-rule-match');
			const message=el('div','pp-field-error');
			message.setAttribute('role','alert');
			let readValue;
			function renderInput(){
				const key=kind.value;
				const current=existing?.kind===key?existing.value:'';
				message.textContent='';
				match.replaceChildren();
				if(key==='GEOSITE'||key==='GEOIP'){
					const values=geo?.[key.toLowerCase()]||[];
					const lookup=input('rule-search',key==='GEOIP'?'搜索国家、地区或分类代码':'搜索分类，例如 google','search');
					const group=select('rule-group',[],'');
					const sorted=[...new Set([...(popular[key]||[]).filter(v=>values.includes(v)),...values])];
					const hint=el('p','pp-muted');
					function filter(preferred){
						const query=lookup.value.toLowerCase().trim();
						const rows=sorted.filter(v=>groupName(key,v).toLowerCase().includes(query));
						const exact=rows.find(v=>v.toLowerCase()===query);
						group.replaceChildren(...rows.map(v=>new Option(groupName(key,v),v)));
						group.disabled=!rows.length;
						if(rows.includes(preferred))group.value=preferred;
						else if(exact)group.value=exact;
						hint.textContent=rows.length?'匹配 '+rows.length+' 个分类':'没有匹配分类，请调整搜索内容。';
					}
					match.append(field('搜索分类',lookup),field('匹配分类',group),hint);
					styleControl(lookup,'search');styleControl(group,null);
					lookup.oninput=()=>filter('');
					filter(current);
					readValue=()=>group.value;
				}else if(key==='NETWORK'){
					const protocol=select('rule-protocol',[['TCP','TCP'],['UDP','UDP']],current||'TCP');
					match.append(field('传输协议',protocol));styleControl(protocol,null);
					readValue=()=>protocol.value;
				}else{
					const [placeholder,hint]=examples[key];
					const entry=input('rule-value',placeholder);
					if(key==='DST-PORT')entry.inputMode='numeric';
					entry.value=current;
					match.append(field('匹配内容',entry,hint));
					styleControl(entry,null);
					readValue=()=>entry.value.trim();
				}
			}
			const confirm=button(existing?'更新规则':'添加到顶部','pp-primary',()=>{
				const key=kind.value;
				let value=readValue();
				const error=text=>{message.textContent=text;};
				if(!value||value.length>253||/[\s,()]/.test(value))return error('请填写或选择有效的匹配条件。');
				if(key.startsWith('DOMAIN')){
					value=value.toLowerCase().replace(/\.$/,'');
					if(!/^[a-z0-9_.-]+$/.test(value)||value.includes('..')||
						(key!=='DOMAIN-KEYWORD'&&(!value.split('.').every(s=>s.length>0&&s.length<=63&&!s.startsWith('-')&&!s.endsWith('-'))||/^[\d.]+$/.test(value))))
						return error('请使用域名或关键词，省略通配符、协议和路径。');
				}
				if(key==='DST-PORT'){
					if(!/^\d+$/.test(value)||Number(value)<1||Number(value)>65535)return error('目标端口应为 1–65535。');
					value=String(Number(value));
				}
				if(key.startsWith('IP-CIDR')&&!/^[\da-f:.]+\/\d{1,3}$/i.test(value))return error('请填写网络地址及前缀长度。');
				const next={kind:key,value,action:target.value,enabled:enabled.box.checked,target:target.value==='proxy'?outlet.value:''};
				if(next.enabled&&duplicate(index,next))return error('已有相同的启用条件，请编辑原规则。');
				if(existing)draft.items[index]=next;
				else draft.items.unshift(next);
				d.close();changed();
			});
			d.append(el('p','pp-muted',existing?'修改后保留在原来的位置。':'新规则排在最前面，优先于已有规则。'),
				field('规则类型',kind),match,field('处理方式',target),destination,enabled.label,message,
				el('div','pp-row',[button('取消','pp-secondary',()=>d.close()),confirm]));
			styleControl(kind,null);styleControl(target,null);styleControl(outlet,'node');
			kind.onchange=renderInput;
			d.oninput=()=>{message.textContent='';};
			renderInput();
			d.showModal();kind.focus();
		}
		function reset(value){
			baseline=clone(value);
			draft=clone(value);
			hits=[];scopeKey='';draw();
		}
		reset(initial);
		return {section,reset,sync,updateHits,dirty,value:()=>clone(draft),localDns:()=>hasCn()&&draft.cnDns};
	}
});
