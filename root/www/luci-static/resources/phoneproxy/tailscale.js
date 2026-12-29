'use strict';
'require baseclass';
'require rpc';

const request=rpc.declare({object:'phoneproxy',method:'tailscale',params:['discover']});
const action=rpc.declare({object:'phoneproxy',method:'tailop',params:['op','id','name','exit']});
const stamp=ts=>new Date(ts*1000).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'});
const pickName=d=>d.name||d.ip||d.mac;
const address=n=>n.exit==='auto:any'?'自动选择':n.exit;
const metadata=({name,id,exit,hostname})=>({name,id,exit,hostname,type:'tailscale',udp:true,source:'Tailscale'});
const labels=rows=>JSON.stringify(rows.map(metadata));

return baseclass.extend({
	create(h,initial){
		const {root,el,button,icon,describe,field,input,select,styleControl,makeToggle,notice,visit,readonly}=h;
		let nodes=initial||[],limit=4,system=null,refreshing=false,writing=false,watching='',message='',tick=0,signature='';
		let generation=0;
		const section=el('section','pp-tail');
		const saved=el('div','pp-ts-rows');
		const titleCount=el('span','pp-count');
		const discovered=el('div','pp-ts-discovered');
		const systemInfo=el('p','pp-muted');
		const failure=el('p','pp-field-error');failure.hidden=true;failure.setAttribute('role','alert');
		const create=button([icon('plus'),'添加出口'],'pp-primary',()=>add());
		const refresh=button([icon('reload'),'刷新'],'pp-secondary',()=>load(true));
		const note=el('p','pp-muted','每个出口使用独立的 Tailscale 身份。添加后先授权并检测，再分配设备。');
		const inventory=el('div','pp-section pp-ts-inventory',[
			el('div','pp-section-head',[
				el('div','pp-row',[el('h3','','我的出口'),titleCount]),
				el('div','pp-row',[refresh,create])
			]),note,failure,saved]);
		const discoveredPanel=el('div','pp-section pp-ts-source',[
			el('div','pp-section-head',[el('div','pp-row',[icon('lan'),el('h3','','路由器发现的出口')])]),
			systemInfo,discovered]);
		const help=el('div','pp-section pp-ts-help',[
			el('div','pp-row',[icon('info'),el('h3','','使用提示')]),
			el('p','pp-muted','远端设备需要启用 Exit Node 并获批。插件独立登录，不更改路由器的 Tailscale 设置。'),
			el('p','pp-muted','固定出口不可用时会阻断发往它的请求。需要自动切换时，可在分配设备时指定备用节点。'),
			el('div','pp-row',[
				button(['分流规则',icon('chevron')],'pp-link',()=>visit('routing')),
				button(['网络诊断',icon('chevron')],'pp-link',()=>visit('diagnose'))])]);
		section.append(inventory,el('div','pp-ts-bottom',[discoveredPanel,help]));
		const blocked=()=>readonly||h.busy()||writing;
		const waiting=()=>nodes.some(n=>n.session?.busy);
		const lookup=id=>nodes.find(n=>n.id===id);
		function error(text=''){failure.textContent=text;failure.hidden=!text;}
		async function run(op,id='',name='',exit=''){
			const result=await action(op,id,name,exit);
			if(!result?.ok)throw new Error(result?.error||'Tailscale 操作未完成。');
			return result;
		}
		function dialog(title,body,confirm,accept){
			const d=E('dialog',{'class':'pp-rebind-dialog pp-ts-dialog','aria-label':title});
			const msg=el('p','pp-field-error');msg.setAttribute('role','alert');
			const close=()=>{if(!submitting)d.close();};
			let submitting=false;
			const save=button(confirm,'pp-primary',async()=>{
				if(submitting||blocked())return;
				submitting=save.disabled=true;
				msg.textContent='';
				try{await accept();d.close();}
				catch(e){msg.textContent=e.message||'操作失败。';}
				finally{submitting=save.disabled=false;}
			});
			d.append(el('div','pp-section-head',[el('h3','',title),describe(button(icon('close'),'pp-icon-button',close),'关闭')]),
				body,msg,el('div','pp-row',[button('取消','pp-secondary',close),save]));
			d.addEventListener('cancel',e=>{if(submitting)e.preventDefault();});
			d.addEventListener('close',()=>d.remove(),{once:true});
			root.append(d);d.showModal();
			return d;
		}
		function add(peer){
			if(blocked())return;
			const name=input('ts-name','如 家庭服务器');name.value=peer?.name||'';name.maxLength=40;
			const mode=select('ts-pick',[['ip','指定 Exit Node'],['auto','由 Tailscale 自动选择']],'ip');
			const ip=input('ts-ip','如 100.64.0.8');ip.value=peer?.ip||'';ip.maxLength=46;
			const specific=field('Tailscale IP',ip,'使用出口机的 Tailscale IPv4 或 IPv6 地址。');
			const automatic=el('p','pp-muted','使用 auto:any，实际出口可能变化。需要固定公网 IP 时请选择指定出口。');
			mode.onchange=()=>{specific.hidden=mode.value==='auto';automatic.hidden=!specific.hidden;};mode.onchange();
			const body=el('div','pp-ts-form',[field('出口备注',name),field('选择方式',mode),specific,automatic,
				el('p','pp-muted','添加只保存本地出口信息。授权和分配设备需要另行操作。')]);
			styleControl(name,'edit');styleControl(ip,'at');styleControl(mode,null);
			dialog('添加 Tailscale 出口',body,'添加出口',async()=>{
				if(!name.value.trim()||mode.value==='ip'&&!ip.value.trim())throw new Error('请填写备注和地址。');
				const result=await run('add','',name.value.trim(),mode.value==='auto'?'auto:any':ip.value.trim());
				await load(false);
				notice('已添加「'+result.node.name+'」，点击「授权并检测」开始登录。');
			});
			name.focus();
		}
		function remove(n){
			if(n.used||h.exits.references(n.id)||h.isPrimary(n.id)){
				error('此出口已被主节点、设备、规则或组引用，请先解除引用并保存。');return;
			}
			dialog('移除 Tailscale 出口',el('p','pp-muted','将删除「'+n.name+'」和它在本机的登录状态。要彻底撤销授权，还需到 Tailscale 管理后台移除 '+n.hostname+'。'),
				'移除并清除登录',async()=>{await run('remove',n.id);await load(false);notice('本机出口和登录记录已删除。');});
		}
		function assign(n){
			const current=h.devices();
			const selected=new Set(current.map(d=>d.mac));
			const devices=[...current,...h.online().filter(d=>!selected.has(d.mac))];
			if(!devices.length){visit('devices');notice('暂未发现在线设备，请刷新或手动添加 MAC。');return;}
			const picked=new Set();
			const choices=el('div','pp-ts-devices');
			for(const d of devices){
				const toggle=makeToggle(pickName(d),false,true);
				toggle.label.append(el('span','pp-muted',(selected.has(d.mac)?'已选 · ':'')+d.mac));
				toggle.box.onchange=()=>{if(toggle.box.checked)picked.add(d.mac);else picked.delete(d.mac);};
				choices.append(toggle.label);
			}
			const mode=select('ts-route',[['keep','保留各设备原有分流'],['global','独立全局代理'],['rule','独立规则代理']],'keep');
			const fallback=select('ts-backup',[['','仅用此出口，失败时阻断'],...h.exits.standbys(n.id)],'');
			const hint=el('p','pp-muted');
			const guide=()=>{
				hint.textContent=(mode.value==='global'?'已接管的公网连接将跳过网站规则。':'直连、拒绝以及指定应用或网站的出口仍优先。')+
					'保留原有 UDP、DNS 和暂停状态。'+(fallback.value?'将创建或复用故障切换组。':'服务退出时的保护在网络设置中开启。');
			};
			mode.onchange=fallback.onchange=guide;guide();
			const body=el('div','pp-ts-form',[el('p','pp-muted',h.needsDefault()?'首次配置会同时将此出口设为默认。请只选择需要代理的设备。':'勾选的在线设备会加入代理名单，已有设备只更新出口。未勾选的设备保持原设置。'),choices,
				field('分流模式',mode),field('出口异常时',fallback),hint]);
			styleControl(mode,null);styleControl(fallback,null);
			dialog('分配「'+n.name+'」',body,'更新设备草稿',async()=>{
				if(!picked.size)throw new Error('请至少勾选一台设备。');
				if(!lookup(n.id))throw new Error('出口已变化，请刷新。');
				const fresh=h.needsDefault();
				if(fresh&&current.some(d=>!picked.has(d.mac)))throw new Error('请先设置其他设备的默认出口，或只勾选需要此出口的设备。');
				if(new Set([...selected,...picked]).size>32)throw new Error('最多可选择 32 台设备。');
				h.exits.distribute([...picked],n,fallback.value);
				h.include([...picked]);
				if(fresh)h.usePrimary(n,true);
				if(mode.value!=='keep')for(const mac of picked)h.profiles.override(mac,mode.value);
				h.changed();
				visit('profiles',[...picked][0]);
				notice('已为 '+picked.size+' 台设备更新草稿，保存并应用后生效。');
			});
		}
		function login(n){
			dialog('授权并检测',el('div','pp-ts-form',[
				el('p','pp-muted','插件将用设备名 '+n.hostname+' 连接 Tailscale。首次登录请在打开的官方页面确认身份，并检查此设备能使用该出口。'),
				el('p','pp-muted','检测会通过此出口访问 Cloudflare，返回公网 IP 和耗时。授权期间请保持此页面打开，无需提供密码或密钥。')]),
				'开始授权',()=>operate(n,'login'));
		}
		async function operate(n,op){
			if(blocked())return;
			writing=true;generation++;error();message='';
			try{
				await run(op,n.id);
				watching=op==='login'?n.id:'';
				await load(false,true);
			}catch(e){error(e.message||'请求未完成。');}
			finally{writing=false;signature='';draw();h.busyChanged();}
		}
		function state(n){
			const s=n.session||{};
			if(s.busy&&s.needsLogin)return ['待授权','warn'];
			if(s.busy&&s.approval)return ['待管理员批准','warn'];
			if(s.busy)return [s.syncing?'同步中':'连接中',''];
			if(s.approval)return ['待管理员批准','warn'];
			if(s.issue){
				const reason={peerMissing:'未找到出口',notOffering:'未提供出口',ownAddress:'地址是本机',syncTimeout:'同步超时',policy:'策略限制'};
				return [reason[s.issue]||'出口设置失败','warn'];
			}
			if(s.needsLogin)return ['需登录','warn'];
			if(s.reachable===true&&s.saved)return ['检测通过','ok'];
			if(s.reachable===false)return [s.saved?'上次检测失败':'尚未授权','warn'];
			return s.saved?['身份已保存','']:['未登录',''];
		}
		function renderNode(n){
			const s=n.session||{},[text,grade]=state(n);
			const badge=el('span','pp-ts-badge',text);badge.dataset.grade=grade;
			const identity=el('div','pp-ts-name',[el('span','pp-avatar',icon('mesh')),
				el('div','pp-condition',[el('strong','',n.name),el('span','pp-muted',address(n))])]);
			const metrics=el('div','pp-condition',[
				el('strong','',s.reachable&&s.ip?s.ip:'—'),el('span','pp-muted',s.time?(s.ms?s.ms+' ms · ':'')+stamp(s.time):'尚未检测')]);
			const status=el('div','pp-condition',[badge,el('span','pp-muted',n.loaded?'已加载':n.used?'已引用':'未分配')]);
			const controls=el('div','pp-row pp-ts-controls');
			const op=(caption,cls,fn,disabled=false)=>{
				const ctl=button(caption,cls,fn);ctl.disabled=blocked()||disabled;controls.append(ctl);return ctl;
			};
			if(s.busy){
				if(s.needsLogin&&!message)op('查看授权','pp-secondary',()=>{watching=n.id;load(false);});
				op('取消','pp-secondary',()=>operate(n,'cancel'));
			}else{
				if(!s.saved||s.needsLogin||s.approval)op('授权并检测','pp-primary',()=>login(n),waiting());
				else{
					op('检测','pp-secondary',()=>operate(n,'probe').catch(e=>error(e.message)),waiting());
					op('分配设备','pp-primary',()=>assign(n));
				}
				const more=describe(op(icon('settings'),'pp-icon-button',()=>options(n)),'管理 '+n.name);
				more.dataset.tsOptions=n.id;
			}
			const row=el('div','pp-ts-row',[identity,status,metrics,controls]);
			const box=el('div','pp-ts-item',[row]);box.dataset.ts=n.id;
			if(s.busy){
				const body=el('div','pp-ts-auth');
				if(watching===n.id&&message){
					const link=E('a',{href:message,target:'_blank',rel:'noopener noreferrer',referrerpolicy:'no-referrer','class':'pp-button pp-primary'},['打开 Tailscale 授权页',icon('arrow')]);
					body.append(el('span','','核对登录设备名 '+n.hostname+'，完成后此处会自动更新。'),link);
				}else body.append(el('span','',s.approval?'等待管理员批准该设备。':s.needsLogin?'点击查看授权，继续登录。':s.syncing?'正在等待 Tailscale 同步设备列表…':'正在建立连接并检验出口，请稍候…'));
				box.append(body);
			}else if(s.message&&s.reachable===false){
				box.append(el('p','pp-muted pp-ts-warning',s.message));
			}
			return box;
		}
		function options(n){
			const box=el('div','pp-ts-form',[el('p','pp-muted','插件身份 · '+n.hostname)]);
			const buttons=[];
			if(n.session?.saved){
				buttons.push(['设为主节点',()=>h.usePrimary(n)],['授权并检测',()=>login(n)]);
			}
			buttons.push(['移除出口',()=>remove(n)]);
			const d=E('dialog',{'class':'pp-rebind-dialog pp-ts-dialog','aria-label':'管理出口'});
			d.append(el('div','pp-section-head',[el('h3','',n.name),describe(button(icon('close'),'pp-icon-button',()=>d.close()),'关闭')]),box);
			for(const [caption,fn] of buttons)box.append(button(caption,'pp-secondary'+(caption==='移除出口'?' pp-prune':''),()=>{d.close();fn();}));
			d.addEventListener('close',()=>d.remove(),{once:true});root.append(d);d.showModal();
		}
		function draw(){
			const sig=JSON.stringify([nodes,system,limit,blocked(),watching,message]);
			if(sig===signature)return;
			signature=sig;
			titleCount.textContent=nodes.length+' / '+limit;
			create.disabled=blocked()||nodes.length>=limit;
			saved.replaceChildren();
			if(nodes.length){
				saved.append(el('div','pp-ts-row pp-ts-head',['出口 / 地址','登录与使用','最近出口 IP / 耗时','操作'].map(n=>el('span','',n))),...nodes.map(renderNode));
			}else{
				saved.append(el('div','pp-empty',[icon('mesh'),el('strong','','尚未添加出口'),el('span','pp-muted','输入远端 Exit Node 的 Tailscale IP，或从下方发现的设备中添加。')]));
			}
			systemInfo.textContent=!system?'正在读取本机 Tailscale…':!system.installed?'未检测到系统 Tailscale 客户端。仍可手动添加并独立登录。':
				!system.connected?'系统客户端未连接。独立登录不受影响。':system.peers.length?'来自系统客户端，仅供选择。插件需要独立授权。':'系统客户端已连接，暂无可见的获批出口。';
			discovered.replaceChildren();
			for(const peer of system?.peers||[]){
				const known=nodes.some(e=>e.exit===peer.ip);
				const pick=button(known?'已添加':'添加','pp-secondary',()=>add(peer));
				pick.disabled=known||blocked()||nodes.length>=limit;
				discovered.append(el('div','pp-ts-peer',[el('div','pp-condition',[el('strong','',peer.name),el('span','pp-muted',peer.ip)]),
					el('span','pp-muted',peer.online?'在线':'离线'),pick]));
			}
		}
		async function load(discover=false,force=false){
			if(refreshing&&!force)return;
			const key=++generation;
			refreshing=true;
			if(discover){refresh.disabled=true;refresh.setAttribute('aria-busy','true');error();}
			try{
				const data=await request(discover);
				if(key!==generation)return;
				if(!data?.ok)throw new Error(data?.error||'无法读取 Tailscale 配置。');
				const changed=labels(nodes)!==labels(data.nodes);
				nodes=data.nodes;limit=data.limit;
				if(data.system)system=data.system;
				if(watching&&lookup(watching)?.session?.busy){
					const status=await run('session',watching);
					if(key!==generation)return;
					message=/^https:\/\/login\.tailscale\.com\/a\/[\w-]{4,256}$/.test(status.url||'')?status.url:'';
				}else watching=message='';
				draw();
				if(changed)h.syncNodes();
				h.busyChanged();
			}catch(e){error(e.message||'读取失败，请刷新。');}
			finally{if(key===generation){refreshing=false;refresh.disabled=false;refresh.removeAttribute('aria-busy');}}
		}
		return {section,nodes:()=>nodes.map(metadata),show:()=>load(true),busy:()=>writing||waiting(),
			poll(){if(!section.hidden&&++tick%5===0)return load(true);if(waiting())return load(false);},
			leave(){watching=message='';signature='';draw();}};
	}
});
