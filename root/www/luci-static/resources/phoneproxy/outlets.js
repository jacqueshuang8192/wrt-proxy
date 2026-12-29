'use strict';
'require baseclass';
'require rpc';
'require phoneproxy.groups as groups';
'require phoneproxy.subscriptions as subscriptions';

const declare=(method,params)=>rpc.declare({object:'phoneproxy',method,params});
const getNodes=declare('nodes',['id']);
const pull=declare('subscribe',['url','cached','allowHttp','id','preview']);
const manage=declare('manage',['id','op','label','token','batch','skip']);
const benchmark=declare('benchmark',['token','index','mode','batch']);
const simulate=declare('match',['target','ip','port','network','mac','routing','options']);
const choices=[
	['single','单节点','只使用主节点'],
	['url-test','自动择优','根据定时 HTTPS 测量选择低延迟的可用节点'],
	['fallback','故障切换','按顺序使用可用节点，主节点恢复后优先使用'],
	['consistent-hashing','负载均衡 · 按目标固定','相同目标尽量使用同一节点'],
	['round-robin','负载均衡 · 轮询','按新连接依次使用不同节点，出口 IP 可能变化'],
	['sticky-sessions','负载均衡 · 会话保持','短时间内尽量保持同一来源和目标的出口']
];
const strategyName=key=>choices.find(x=>x[0]===key)?.[1]||'单节点';
const stamp=t=>new Date(t*1000).toLocaleString('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'});
const sourceName=s=>s.label || (s.host+(s.port!== (s.scheme==='http'?80:443)?':'+s.port:''));
const defaults=()=>({strategy:'single',members:[],assignments:{},interval:120,tolerance:80,groups:[]});
const intervals=[['30','30 秒'],['60','1 分钟'],['120','2 分钟'],['300','5 分钟'],['600','10 分钟']];
const tolerances=[['0','0 ms'],['30','30 ms'],['50','50 ms'],['80','80 ms'],['100','100 ms'],['200','200 ms'],['500','500 ms']];
const newId=()=>Array.from(crypto.getRandomValues(new Uint8Array(12)),v=>v.toString(16).padStart(2,'0')).join('');
const copy=v=>JSON.parse(JSON.stringify(v));
const nodeText=n=>n.name+' · '+n.type.toUpperCase();
const grade=test=>test?.alive?'ok':test?'bad':'';

return baseclass.extend({
	async load(first){
		first.catalogs=[];
		for(const source of first.feeds||[]){
			const c=await L.resolveDefault(getNodes(source.id),null);
			if(c?.ok)first.catalogs.push(c);
			else first.catalogError=true;
		}
		return first;
	},
	create(h,first){
		const {root,el,icon,button,describe,field,input,select,styleControl,makeToggle,notice,readonly}=h;
		let catalogs=first.catalogs||[], primary=null, cfg=first.config, status=first.status;
		let current=catalogs.find(c=>c.source.id===cfg.subscription?.id||c.currentId) || catalogs[0];
		let plan=copy(cfg.egress||defaults());
		let working=false, testing=false, cancel=false, running='', adding=!current&&!cfg.subscription;
		let lastView='', lastHealth='';
		const primaryId=()=>h.mode()==='tailscale'?h.tailId():h.mode()==='subscription'?
			primary?.id||(cfg.mode==='subscription'?cfg.primaryId||catalogs.find(c=>c.currentId)?.currentId:null):null;
		const primaryName=()=>(h.mode()==='subscription'&&primary?.name) || h.nodeName() || '未设置主节点';
		const activeCatalog=()=>catalogs.find(c=>c.source.id===cfg.subscription?.id)||catalogs.find(c=>c.currentId);
		const all=()=>[...h.tailNodes(),...catalogs.flatMap(c=>c.nodes.map(n=>({...n,source:sourceName(c.source),test:c.tests?.[n.id],token:c.token})))];
		const entries=()=>{
			const list=all();
			for(const old of cfg.savedNodes||[])if(!list.some(n=>n.id===old.id))list.push({...old,source:'已固定的节点快照'});
			return list;
		};
		function dialog(title,content,confirmText,onConfirm){
			const d=E('dialog',{'class':'pp-rebind-dialog pp-feed-dialog','aria-label':title});
			const close=()=>d.close();
			const confirm=button(confirmText,'pp-primary',async()=>{
				confirm.disabled=true;
				try{await onConfirm();close();}
				catch(e){msg.textContent=e.message||'操作失败，请重试。';}
				finally{confirm.disabled=false;}
			});
			const msg=el('div','pp-field-error');
			d.append(el('div','pp-section-head',[el('h3','',title),describe(button(icon('close'),'pp-icon-button',close),'关闭')]),content,msg,
				el('div','pp-row',[button('取消','pp-secondary',close),confirm]));
			root.append(d);
			d.addEventListener('close',()=>d.remove(),{once:true});
			d.showModal();return d;
		}

		// Saving a feed is independent of choosing an outbound. The browser
		// retains the entered URL only until a successful authenticated pull.
		const source=select('feed',[],'');
		source.setAttribute('aria-label','已保存的订阅');
		const add=button([icon('plus'),'添加订阅'],'pp-secondary',()=>{
			adding=true;url.value='';syncSource();url.focus();
		});
		const rename=describe(button(icon('edit'),'pp-icon-button',()=>{
			const ctl=input('feed-label','例如 家庭网络');ctl.maxLength=48;ctl.value=current.source.label||'';
			dialog('订阅备注',field('名称',ctl,'留空时显示订阅服务器地址。'),'保存备注',async()=>changeFeed('rename',ctl.value.trim()));
		}),'修改订阅备注');
		const remove=describe(button(icon('trash'),'pp-icon-button',()=>dialog('移除订阅',
			el('p','pp-muted','将删除本机保存的这个订阅及其节点。正在使用的订阅无法删除。'),'确认移除',async()=>changeFeed('remove',''))),'移除订阅');
		const sourceRow=el('div','pp-feed-row',[source,el('div','pp-row',[rename,remove,add])]);
		styleControl(source,'node');
		const sourceInfo=el('div','pp-feed-info');
		const url=describe(input('subscription','粘贴 HTTPS 或 HTTP 订阅链接','password'),'订阅地址');
		const allow=makeToggle('允许本次通过 HTTP 拉取',false,true);allow.box.id='pp-allow-http';
		const caution=el('div','pp-http-warning',[el('div','pp-row',[icon('alert'),el('strong','','HTTP 明文传输')]),
			el('p','','链接和节点信息可能被读取或篡改，优先使用 HTTPS。'),allow.label]);
		const urlField=field('订阅地址',url,'拉取成功会将完整列表保存到路由器，当前出口保持不变。');
		styleControl(url,'link');
		const cancelInput=button('取消','pp-secondary',()=>{url.value='';adding=false;syncSource();h.changed();});
		const submit=button('','pp-primary',()=>{
			if(!adding&&plain()){
				const target=current?.source.id;
				dialog('本次通过 HTTP 更新？',el('p','pp-muted','HTTP 会明文传输订阅链接和节点信息，途中可能被读取或篡改。更新失败会继续保留现有节点。'),
					'确认本次更新',async()=>{
						if(target!==current?.source.id||adding)throw new Error('订阅选择已变化，请重试。');
						await download(true);
					});
			}else download();
		});
		const feedback=el('div','pp-sub-feedback');feedback.setAttribute('role','status');
		const tools=el('div','pp-sub-buttons',[submit,cancelInput]);
		const smart=subscriptions.create({...h,stamp,dialog,feed:()=>current,adding:()=>adding,draw:drawNodes,
			disabled:()=>working||testing||readonly,replaceLocal,tell,protectedIds,
			refresh(){syncSource();drawNodes();refreshPlan(true);h.changed();}});
		const sub=el('div','pp-subscription',[sourceRow,sourceInfo,urlField,caution,tools,smart.info,feedback]);
		function sourceMeta(){return current?.source || cfg.subscription;}
		function plain(){return adding?/^http:\/\//i.test(url.value.trim()):sourceMeta()?.scheme==='http';}
		function tell(text,bad=false){feedback.textContent=text;feedback.dataset.error=bad?'yes':'no';}
		function syncSource(reset=true){
			smart.sync();
			const meta=sourceMeta();
			if(reset)allow.box.checked=false;
			sourceRow.hidden=!catalogs.length&&!meta;
			source.parentElement.hidden=rename.hidden=remove.hidden=!current;
			source.replaceChildren(...catalogs.map(c=>new Option(sourceName(c.source)+' · '+c.nodes.length+' 个节点',c.source.id)));
			if(current)source.value=current.source.id;
			source.disabled=rename.disabled=remove.disabled=add.disabled=working||testing||readonly;
			add.hidden=adding;urlField.hidden=!adding;
			cancelInput.hidden=!adding||!meta;
			sourceInfo.hidden=!meta||adding;
			if(meta)sourceInfo.replaceChildren(icon(current?'circleCheck':'info'),el('span','',current?
				'已保存到路由器 · '+meta.scheme.toUpperCase()+' · '+stamp(meta.updated)+' 更新'+(current.skipped?' · 已跳过 '+current.skipped+' 项':''):
				'旧版只保存了当前节点和订阅地址。更新一次即可保留整个列表。'));
			caution.hidden=!adding||!plain();allow.box.disabled=working||testing||readonly;
			submit.disabled=working||testing||readonly||(adding&&plain()&&!allow.box.checked);
			submit.replaceChildren(icon(working?'loader':'reload'),working?'正在拉取…':adding?'拉取并保存':'更新订阅');
			submit.setAttribute('aria-busy',String(working));
			url.disabled=working||testing||readonly;
			sub.classList.toggle('pp-existing-feed',!adding&&!!meta);
			url.dispatchEvent(new Event('pp-reset'));
		}
		async function changeFeed(op,label){
			if(!current||readonly||working||testing)throw new Error('当前无法操作订阅。');
			const result=await manage(current.source.id,op,label,current.token,'','[]');
			if(!result.ok)throw new Error(result.error);
			if(op==='remove'){
				if(primary?.token===current.token)primary=null;
				catalogs=catalogs.filter(c=>c!==current);current=catalogs[0];
				adding=!current&&!cfg.subscription;
			}else current.source.label=label;
			tell(op==='remove'?'已移除本机订阅。':'已更新备注。');
			syncSource();drawNodes();refreshPlan(true);h.changed();
		}
		async function download(confirmed=false){
			if(working||readonly||testing||h.busy())return;
			const address=adding?url.value.trim():'';
			if(adding&&!/^https?:\/\//i.test(address)){tell('请输入完整的订阅链接。',true);url.focus();return;}
			if(plain()&&!confirmed&&!allow.box.checked){allow.box.focus();return;}
			working=true;syncSource(false);h.busyChanged();tell('正在拉取并验证订阅…');
			try{
				const r=await pull(address,false,plain(),adding?'':current?.source.id||'',true);
				if(!r?.ok)throw new Error(r?.error||'订阅拉取失败。');
				if(r.preview){
					const feed=catalogs.find(c=>c.source.id===r.id);
					if(!feed)throw new Error('订阅列表已更改，请刷新。');
					url.value='';adding=false;current=feed;tell('');
					await smart.update(feed,r);return;
				}
				const c=await L.resolveDefault(getNodes(r.source.id),null);
				current=c?.ok?c:r;
				catalogs=[current,...catalogs.filter(x=>x.source.id!==r.source.id)];
				if(primary&&!all().some(n=>n.token===primary.token))primary=null;
				url.value='';adding=false;query.value='';query.dispatchEvent(new Event('pp-reset'));
				tell('已保存 '+r.nodes.length+' 个节点。选择主节点或为设备指定出口后再应用。');
				drawNodes();refreshPlan(true);h.changed();
			}catch(e){tell(e.message||'未能更新订阅，原列表仍然可用。',true);}
			finally{working=false;syncSource();h.busyChanged();drawNodes();}
		}
		url.oninput=()=>{tell('');syncSource();};
		url.onkeydown=e=>{if(e.key==='Enter'){e.preventDefault();submit.click();}};
		allow.box.onchange=()=>syncSource(false);
		source.onchange=()=>{
			current=catalogs.find(c=>c.source.id===source.value);adding=false;
			query.value=url.value='';query.dispatchEvent(new Event('pp-reset'));tell('');syncSource();drawNodes();h.changed();
		};

		const search=describe(input('sub-search','搜索节点或协议','search'),'搜索已保存节点');
		const query=search;
		const order=describe(select('node-order',[['source','原始顺序'],['delay','延迟优先'],['speed','速度优先'],['score','稳定优先']],'source'),'节点排序');
		const batch=button('全部测速','pp-secondary',()=>{if(testing){cancel=true;batch.disabled=true;progress.textContent='当前节点测完后停止';}else runTests(listNodes());});
		const testMode=describe(select('speed-mode',[['quick','快速检测'],['standard','标准测速'],['deep','深度测速']],'standard'),'测速方式');
		const toolbar=el('div','pp-node-toolbar',[query,order,testMode,smart.favorites,batch]);
		styleControl(testMode,null);
		const prune=button([icon('trash'),'清理不可用节点'],'pp-secondary pp-prune',()=>runTests(current.nodes,true));
		const recover=button('恢复已清理','pp-secondary pp-restore',smart.recover);
		const pruneTools=el('div','pp-clean-tools',[smart.dedup,prune,recover]);
		const cleanup=el('div','pp-cleanup',[el('p','pp-muted','双站复测失败后移入回收站，保留收藏和已引用的节点。'),pruneTools]);
		const testHint=el('p','pp-muted pp-bench-info');
		testMode.onchange=()=>{testHint.textContent=({quick:'只检查连通性和延迟，不下载测速样本。',standard:'每个可用节点下载 256 KiB 样本并检测出口 IP。',deep:'重复测量延迟并显示波动范围，下载 1 MiB 样本并检测出口 IP。'})[testMode.value];};
		testMode.onchange();
		styleControl(query,'search');styleControl(order,null);
		const progress=el('p','pp-muted');
		progress.setAttribute('role','status');
		const rows=el('div','pp-node-rows');
		const heading=el('div','pp-node-row pp-node-head',['节点 / 协议','稳定性','延迟','下载速度','出口 IP','操作'].map(v=>el('span','',v)));
		const goPlan=button(['配置出口策略',icon('arrow')],'pp-link',()=>h.visit('outlets'));
		const savedTitle=el('h3','','已保存节点');
		const nodePanel=el('section','pp-node-panel',[el('div','pp-section-head',[savedTitle,goPlan]),cleanup,toolbar,progress,
			testHint,heading,rows]);
		sub.append(nodePanel);
		function listNodes(){
			const needle=query.value.trim().toLowerCase();
			const nodes=(current?.nodes||[]).filter(n=>(!smart.starred()||n.favorite)&&nodeText(n).toLowerCase().includes(needle));
			const tests=current?.tests||{};
			if(order.value==='score')nodes.sort((a,b)=>(tests[b.id]?.score??-1)-(tests[a.id]?.score??-1));
			if(order.value==='delay')nodes.sort((a,b)=>(tests[a.id]?.ms??Infinity)-(tests[b.id]?.ms??Infinity));
			if(order.value==='speed')nodes.sort((a,b)=>(tests[b.id]?.mbps??-1)-(tests[a.id]?.mbps??-1));
			return nodes;
		}
		query.oninput=order.onchange=drawNodes;
		function drawNodes(){
			nodePanel.hidden=!current;
			if(!current)return;
			const nodes=listNodes();
			const protectedNodes=new Set(protectedIds());
			prune.disabled=recover.disabled=readonly||working||testing;
			testMode.disabled=working||testing;
			recover.hidden=!current.removed;
			recover.textContent='回收站 ('+(current.removed||0)+')';
			savedTitle.textContent='已保存节点 · '+current.nodes.length;
			batch.disabled=readonly||working||(!testing&&!nodes.length)||cancel;
			batch.replaceChildren(icon(testing?'loader':'pulse'),testing?'停止测速':query.value?'测速筛选结果':'全部测速');
			batch.setAttribute('aria-busy',String(testing));
			const scroll=rows.scrollTop;
			const frag=document.createDocumentFragment();
			for(const n of nodes){
				const t=current.tests?.[n.id],chosen=n.id===primaryId();
				const pick=button(chosen?(primary?'待应用':'主节点'):'设为主节点',chosen?'pp-link pp-node-chosen':'pp-secondary',()=>{
					if(chosen||readonly||testing||working)return;
					const before=primaryId();
					primary={...n,token:current.token};
					if(plan.members.includes(n.id)){
						plan.members=plan.members.map(id=>id===n.id?before:id).filter(Boolean);
						if(!plan.members.length)plan.strategy='single';
					}
					drawNodes();refreshPlan(true);h.changed();tell('主节点已选。保存并应用后生效。');
				});
				pick.disabled=readonly||working||testing||chosen;
				const one=button(n.id===running?'测速中…':'测速','pp-link pp-node-test',()=>runTests([n]));
				one.disabled=readonly||working||testing;
				const latency=el('span','pp-latency',n.id===running?'测试中':t?.ms?t.ms+' ms':t?'不可用':'未测速');
				if(t?.alive===false&&(protectedNodes.has(n.id)||current.protected?.includes(n.id))){
					latency.append(el('small','pp-muted','引用保护'));
				}
				if(t?.jitter!=null&&t?.attempts>=3)latency.append(el('small','pp-muted','波动 '+t.jitter+' ms'));
				latency.dataset.grade=grade(t);latency.title=t?stamp(t.time)+' · '+t.detail:'';
				const row=el('div','pp-node-row',[
					el('div','pp-node-ident',[smart.star(n),el('div','pp-condition',[el('strong','',n.name),el('span','pp-muted',n.type.toUpperCase()+(t?' · '+stamp(t.time):''))])]),smart.score(t),
					latency,el('span','pp-speed',t?.mbps!=null?t.mbps+' Mbps'+(t.sampleTime&&t.sampleTime!==t.time?'（上次）':''):'—'),
					el('span','pp-exit-ip',t?.exit||'—'),el('div','pp-row',[one,pick])
				]);
				row.dataset.node=n.id;
				frag.append(row);
			}
			if(!nodes.length)frag.append(el('p','pp-no-rules','没有匹配的节点。'));
			rows.replaceChildren(frag);rows.scrollTop=scroll;
		}
		function protectedIds(){
			const rules=h.policies();
			const ids=new Set([primaryId(),cfg.primaryId,...(cfg.savedNodes||[]).map(n=>n.id),
				...plan.members,...Object.values(plan.assignments),
				...plan.groups.flatMap(g=>g.members),...rules.flatMap(r=>[r?.fallbackTarget,...(r?.items||[]).map(i=>i.target)])]);
			return [...ids].filter(id=>id&&!id.startsWith('group-'));
		}
		async function replaceLocal(feed,operation,nonce='',label=''){
			if(current!==feed||readonly)throw new Error('订阅选择已变化，请刷新列表。');
			const result=await manage(feed.source.id,operation,label,feed.token,nonce,JSON.stringify(protectedIds()));
			if(!result.ok)throw new Error(result.error||'订阅库未修改。');
			const updated=await getNodes(feed.source.id);
			if(!updated.ok)throw new Error('已修改本地列表，请刷新页面。');
			if(primary?.token===feed.token){
				const entry=updated.nodes.find(n=>n.id===primary.id);
				primary=entry?{...entry,token:updated.token}:null;
			}
			catalogs=catalogs.map(c=>c===feed?updated:c);
			current=updated;
			query.value='';query.dispatchEvent(new Event('pp-reset'));
			return result.changed;
		}
		async function runTests(nodes,clean=false){
			if(working||testing||readonly||!current||!nodes.length)return;
			const feed=current,nonce=clean?newId():'',type=clean?'verify':testMode.value;
			testing=true;cancel=false;let done=0,ok=0;
			syncSource();h.busyChanged();
			try{
				for(const n of nodes){
					if(cancel||!root.isConnected)break;
					running=n.id;drawNodes();
					progress.textContent=(clean?'双站复测 ':'测速 ')+(done+1)+' / '+nodes.length+' · '+n.name;
					const r=await benchmark(feed.token,n.index,type,nonce);
					if(!r?.ok||r.id!==n.id)throw new Error(r?.error||'节点列表有变化，请刷新。');
					if(!feed.tests)feed.tests={};
					feed.tests[n.id]=r;done++;if(r.alive)ok++;
				}
				if(clean){
					if(cancel||!root.isConnected||done!==nodes.length){progress.textContent='已停止复测，没有清理任何节点。';return;}
					const removed=await replaceLocal(feed,'prune',nonce);
					progress.textContent='复测 '+done+' 个，清理 '+removed+' 个，保留 '+(done-removed)+' 个。'+(removed?'可在回收站恢复。':'');
				}else progress.textContent=(cancel?'已停止':'测速完成')+' · '+done+' 个节点，'+ok+' 个通过，'+(done-ok)+' 个未通过';
			}catch(e){progress.textContent=e.message||'未完成检测，原列表保持不变。';}
			finally{testing=false;cancel=false;running='';syncSource();drawNodes();refreshPlan(true);h.busyChanged();}
		}

		const section=el('section','pp-outlets');
		const strategy=select('strategy',choices,plan.strategy);
		const interval=select('health-interval',intervals,String(plan.interval));
		const tolerance=select('strategy-tolerance',tolerances,String(plan.tolerance));
		const toleranceField=field('切换阈值',tolerance,'新节点至少快这么多才切换。');
		tolerance.onchange=()=>{plan.tolerance=Number(tolerance.value);planChange();};
		styleControl(tolerance,null);
		const help=el('p','pp-muted');
		const currentHealth=el('div','pp-live-strategy');
		const bigTitle=el('h3','','默认出口');
		const chooseMain=button(['管理节点',icon('chevron')],'pp-link',()=>h.visit('nodes'));
		const linked=el('div','pp-section pp-egress-default',[
			el('div','pp-section-head',[bigTitle,chooseMain]),currentHealth,
			el('div','pp-outlet-options',[field('出口模式',strategy),field('健康检查间隔',interval)]),toleranceField,help
		]);
		styleControl(strategy,'route');styleControl(interval,null);
		const memberSelect=describe(select('member',[],''),'选择要添加的节点');
		const memberAdd=button([icon('plus'),'加入'],'pp-secondary',()=>{
			const id=memberSelect.value;
			if(!id||plan.members.includes(id)||plan.members.length>=15)return;
			plan.members.push(id);planChange();
		});
		const memberForm=el('div','pp-row pp-member-form',[memberSelect,memberAdd]);
		styleControl(memberSelect,'plus');
		const memberRows=el('div','pp-member-list');
		const memberTitle=el('h3','','节点顺序');
		const memberNote=el('p','pp-muted');
		const pool=el('div','pp-pool',[el('div','pp-section-head',[memberTitle,el('span','pp-count')]),memberRows,memberForm,memberNote]);
		linked.append(pool);
		const individual=el('div','pp-assign-list');
		const deviceCard=el('section','pp-section pp-individual',[
			el('div','pp-section-head',[el('h3','','设备独立出口'),button(['管理设备',icon('chevron')],'pp-link',()=>h.visit('devices'))]),
			el('p','pp-muted','选择默认出口、自定义组或固定节点。网站规则指定的出口优先，直连和拒绝规则仍然生效。'),individual
		]);
		deviceCard.append(button([icon('panels'),'管理代理组',icon('chevron')],'pp-link pp-group-link',()=>h.visit('groups')));
		section.append(linked,deviceCard);
		const groupPage=groups.create({...h,plan:()=>plan,status:()=>status,sources:()=>catalogs.map(c=>[c.source.id,sourceName(c.source)]),nodes:entries,confirm:dialog,choices,
			intervals,tolerances,newId,strategyName,commit:value=>{plan.groups=value;planChange();}});
		function selectionOptions(){
			return {groups:plan.groups.map(g=>[g.id,g.name+' · '+strategyName(g.strategy)]),
				tailscale:h.tailNodes().map(n=>[n.id,n.name+' · '+n.exit]),
				nodes:entries().filter(n=>n.type!=='tailscale').map(n=>[n.id,nodeText(n)])};
		}
		function addChoices(s){
			const options=selectionOptions();
			for(const [key,label] of [['groups','代理组'],['tailscale','Tailscale 出口'],['nodes','固定节点']]){
				if(!options[key].length)continue;
				const group=E('optgroup',{label});
				for(const [id,text] of options[key])group.append(new Option(text,id));
				s.append(group);
			}
		}
		function targetName(id){
			if(!id)return '跟随设备出口';
			return plan.groups.find(g=>g.id===id)?.name||entries().find(n=>n.id===id)?.name||'原出口不可用';
		}
		function planChange(){refreshPlan(true);h.changed();}
		strategy.onchange=()=>{plan.strategy=strategy.value;planChange();};
		interval.onchange=()=>{plan.interval=Number(interval.value);planChange();};
		function options(nodes,skip=[]){
			return nodes.filter(n=>!skip.includes(n.id)).map(n=>new Option(
				nodeText(n)+(n.test?.ms?' · '+n.test.ms+' ms':n.test?' · 未通过':'')+(catalogs.length>1?' · '+n.source:''),n.id));
		}
		function live(){
			const health=status?.group;
			const sig=JSON.stringify([health,status?.state,cfg.egress]);
			if(sig===lastHealth)return;lastHealth=sig;
			const current=health?.current;
			currentHealth.replaceChildren(icon('pulse'),el('div','',[el('strong','',status?.state==='running'?
				'生效中 · '+strategyName(cfg.egress?.strategy):'代理未运行'),
				el('p','pp-muted',current?'正在使用 '+current:cfg.egress?.strategy==='single'?
					cfg.node?.name||'尚未选择主节点':'健康状态按节点更新，实际出口可查看连接日志。')]));
			for(const item of memberRows.querySelectorAll('[data-live]')){
				const s=health?.members?.find(x=>x.id===item.dataset.live);
				const isCurrent=item.dataset.live!=='primary'||!primary;
				item.textContent=!isCurrent||!s?'':(s.current?'当前 · ':'')+
					(s.delay?s.delay+' ms':s.alive===false?'不可用':'检测中');
				item.dataset.grade=!s||!isCurrent?'':s.alive===false?'bad':s.delay?'ok':'';
			}
		}
		function refreshPlan(force=false){
			const devices=h.selected();
			groupPage.draw();
			const signature=JSON.stringify([devices,primaryId(),primaryName(),plan]);
			if(!force&&lastView===signature){live();return;}
			lastView=signature;
			const nodes=entries();
			const single=plan.strategy==='single';
			strategy.value=plan.strategy;
			tolerance.value=String(plan.tolerance);toleranceField.hidden=plan.strategy!=='url-test';
			if(!Array.from(interval.options).some(o=>o.value===String(plan.interval)))interval.append(new Option(plan.interval+' 秒',String(plan.interval)));
			interval.value=String(plan.interval);interval.disabled=single;
			help.textContent=choices.find(v=>v[0]===plan.strategy)?.[2]+'。'+(single?'': '检测通过后仅新连接会切换，已建立的连接不会迁移。');
			memberForm.hidden=memberNote.hidden=single;
			memberTitle.textContent=single?'主节点':plan.strategy==='fallback'?'故障切换顺序':'负载均衡成员';
			pool.querySelector('.pp-count').textContent=(single?1:plan.members.length+1)+' 个节点';
			memberRows.replaceChildren();
			const members=['primary',...(single?[]:plan.members)];
			for(const [index,id] of members.entries()){
				const n=nodes.find(v=>v.id===id);
				const name=index?n?.name||'节点已移除':primaryName();
				const hint=index?(plan.strategy==='fallback'?'备用 '+index:'成员 '+(index+1)):'主节点';
				const health=el('span','pp-health');health.dataset.live=id;
				const row=el('div','pp-member-row',[el('span','pp-order',String(index+1)),
					el('div','pp-condition',[el('strong','',name),el('span','pp-muted',hint+(n?' · '+n.type.toUpperCase():''))]),health]);
				if(index){
					const move=by=>{
						const to=index-1+by;
						if(to<0||to>=plan.members.length)return;
						plan.members.splice(index-1,1);plan.members.splice(to,0,id);planChange();
					};
					const up=describe(button(icon('arrowUp'),'pp-icon-button',()=>move(-1)),'上移 '+name);
					const down=describe(button(icon('arrowDown'),'pp-icon-button',()=>move(1)),'下移 '+name);
					up.disabled=index===1;down.disabled=index===plan.members.length;
					const drop=describe(button(icon('close'),'pp-icon-button',()=>{plan.members.splice(index-1,1);planChange();}),'移除 '+name);
					row.append(el('div','pp-rule-ops',[up,down,drop]));
				}
				memberRows.append(row);
			}
			const candidates=options(all(),[primaryId(),...plan.members]);
			memberSelect.replaceChildren(new Option(candidates.length?'选择节点':'没有其他可选节点',''),...candidates);
			memberSelect.disabled=!candidates.length||plan.members.length>=15;
			memberAdd.disabled=true;memberSelect.onchange=()=>{memberAdd.disabled=!memberSelect.value;};
			memberNote.textContent=!all().length?'请先在节点与订阅页保存节点或添加 Tailscale 出口。':
				plan.members.length?'列表中的节点会定时通过 Cloudflare 检查可用性，全部失败时不会自动直连。':'请至少添加一个其他节点。';
			individual.replaceChildren();
			if(!devices.length)individual.append(el('p','pp-no-rules','请先在设备管理中勾选设备。'));
			for(const [i,d] of devices.entries()){
				const assigned=plan.assignments[d.mac]||'';
				const route=select('device-exit-'+i,[['','跟随默认 · '+strategyName(plan.strategy)]],'');
				addChoices(route);route.value=assigned;
				route.setAttribute('aria-label','设备出口 '+d.mac);
				route.onchange=()=>{
					if(route.value)plan.assignments[d.mac]=route.value;else delete plan.assignments[d.mac];
					h.changed();
					individual.querySelector('#'+route.id)?.focus({preventScroll:true});
				};
				const row=el('div','pp-assignment',[el('span','pp-avatar',icon('phone')),el('div','pp-condition',[
					el('strong','',d.name||d.ip||'未命名设备'),el('span','pp-muted',d.mac)]),route]);
				row.dataset.assignment=d.mac;
				individual.append(row);styleControl(route,null);
			}
			lastHealth='';live();
		}
		function planValue(){
			const result=copy(plan);
			const devices=new Set(h.selected().map(d=>d.mac));
			for(const mac of Object.keys(result.assignments))if(!devices.has(mac))delete result.assignments[mac];
			return result;
		}
		function validate(){
			const selected=planValue();
			if(selected.strategy!=='single'&&!selected.members.length){
				h.visit('outlets');memberSelect.focus();throw new Error('请至少加入一个备用或负载均衡节点。');
			}
			for(const d of h.selected()){
				if(h.network(d.mac).paused||h.network(d.mac).udp!=='proxy')continue;
				const binding=selected.assignments[d.mac];
				const used=binding?[binding]:selected.strategy==='single'?[]:[...selected.members];
				const rules=h.routing(d.mac);
				if(rules.mode==='rule')used.push(...rules.items.filter(r=>r.enabled).map(r=>r.target),rules.fallbackTarget);
				for(const g of selected.groups)if(used.includes(g.id))used.push(...g.members);
				const bad=entries().find(n=>used.includes(n.id)&&!n.udp);
				if(bad){h.visit('outlets');throw new Error(bad.name+' 不支持 UDP 转发，请更换该节点或调整网络设置。');}
			}
			return selected;
		}
		function reset(next){
			cfg=next;primary=null;plan=copy(cfg.egress||defaults());
			for(const feed of catalogs){
				feed.protected=feed.nodes.filter(n=>n.id===cfg.primaryId||cfg.savedNodes?.some(x=>x.id===n.id)).map(n=>n.id);
			}
			current=activeCatalog()||current||catalogs[0];adding=!current&&!cfg.subscription;
			url.value=query.value='';query.dispatchEvent(new Event('pp-reset'));progress.textContent='';
			tell(first.catalogError?'部分本地列表读取失败，请检查路由器存储或刷新页面。':'',!!first.catalogError);
			syncSource();drawNodes();refreshPlan(true);
		}
		function predicted(mac){
			const pinned=plan.assignments[mac];
			if(pinned)return targetName(pinned);
			if(plan.strategy==='single')return primaryName();
			if(['fallback','url-test'].includes(plan.strategy)&&!primary&&status.group?.current&&cfg.egress?.strategy===plan.strategy&&
				JSON.stringify(plan)===JSON.stringify(cfg.egress))return strategyName(plan.strategy)+' · 当前 '+status.group.current;
			return strategyName(plan.strategy);
		}
		return {sub,section,url,reset,validate,predicted,selectionOptions,addChoices,targetName,groups:groupPage.section,primary:()=>primary,wait:()=>working||testing,
			references:id=>protectedIds().includes(id),
			refresh(){refreshPlan(true);},
			tailPrimary(id){
				const old=primaryId();
				if(!plan.members.includes(id))return;
				plan.members=plan.members.map(k=>k===id?old:k).filter(k=>k&&k!==id);
				if(!plan.members.length)plan.strategy='single';
			},
			standbys:id=>all().filter(n=>n.id!==id).map(n=>[n.id,nodeText(n)]),
			distribute(devices,n,backup){
				let target=n.id;
				if(backup){
					const existing=plan.groups.find(g=>g.strategy==='fallback'&&!g.dynamic&&g.members.length===2&&g.members[0]===n.id&&g.members[1]===backup);
					if(existing)target=existing.id;
					else{
						if(plan.groups.length>=16)throw new Error('代理组已达到 16 个，请先移除闲置的分组。');
						target='group-'+newId();
						const base=Array.from(n.name).slice(0,25).join('')+' · 主备';
						let name=base,num=1;
						while(plan.groups.some(g=>g.name.toLowerCase()===name.toLowerCase()))name=base+' '+(++num);
						plan.groups.push({id:target,name,strategy:'fallback',members:[n.id,backup],interval:120,tolerance:80});
					}
				}
				for(const mac of devices)plan.assignments[mac]=target;
				refreshPlan(true);
			},
			catalogs(items){
				const id=current?.source.id;
				catalogs=items;current=items.find(s=>s.source.id===id)||items[0];
				syncSource();drawNodes();refreshPlan(true);
			},
			adopt(next){
				// Only an unchanged dynamic group may receive an automatic member update.
				for(const g of plan.groups){
					if(!g.dynamic)continue;
					const old=cfg.egress.groups.find(x=>x.id===g.id);
					const updated=next.egress.groups.find(x=>x.id===g.id);
					if(updated&&JSON.stringify(g)===JSON.stringify(old))g.members=copy(updated.members);
				}
				cfg=next;refreshPlan(true);
			},
			assigned:mac=>plan.assignments[mac]||'',
			assign(mac,id){if(id)plan.assignments[mac]=id;else delete plan.assignments[mac];refreshPlan(true);},
			feedDirty:()=>!!primary||!!url.value.trim(),
			dirty:()=>JSON.stringify(planValue())!==JSON.stringify(cfg.egress||defaults()),
			onMode(){syncSource();drawNodes();},
			sync(){refreshPlan();},
			bind(old,address){if(plan.assignments[old]){plan.assignments[address]=plan.assignments[old];delete plan.assignments[old];}},
			status(s){status=s;live();groupPage.draw();},
			selection(){
				if(working||testing)throw new Error('请等待订阅操作完成。');
				if(url.value.trim()){h.visit('nodes');url.focus();throw new Error('请先拉取并保存订阅，或清空地址。');}
				if(primary)return {token:primary.token,index:primary.index};
				if(cfg.mode!=='subscription'||!cfg.node){h.visit('nodes');throw new Error('请从已保存的列表中指定主节点。');}
				return undefined;
			}
		};
	},
	matcher(h){
		const {el,icon,input,select,button,field,styleControl}=h;
		const target=input('match-target','域名或 IP 地址');
		const ip=input('match-ip','可选，已知的解析 IP');
		const protocol=select('match-network',[['TCP','TCP'],['UDP','UDP']],'TCP');
		const device=select('match-device',[],'');
		device.setAttribute('aria-label','测试设备');
		const port=input('match-port','443','number');port.value='443';port.min='1';port.max='65535';
		const result=el('div','pp-preview-result');
		result.hidden=true;result.setAttribute('role','status');
		const run=button([icon('pulse'),'测试规则'],'pp-secondary',async()=>{
			if(!target.value.trim()||!port.value||!port.checkValidity()){result.hidden=false;result.textContent='请填写域名或 IP 和有效端口。';return;}
			run.disabled=true;
			const key=JSON.stringify(h.policy(device.value));
			try{
				const r=await simulate(target.value.trim(),ip.value.trim(),Number(port.value),protocol.value,device.value,key,JSON.stringify(h.network(device.value)));
				if(!r.ok)throw new Error(r.error);
				const action={direct:'直连',proxy:'代理',reject:'拒绝',dns:'DNS 接管'}[r.action]||'待确认';
				result.textContent=action+(r.action==='proxy'?' → '+(r.outlet?h.targetName(r.outlet):h.predicted(device.value)):'')+' · '+(r.rank?'第 '+r.rank+' 条 · ':'')+r.rule+
					(r.ipKnown===false?' · 未填 IP，不匹配 IP 类规则':'');
			}catch(e){result.textContent=e.message||'规则测试未完成。';}
			finally{run.disabled=false;result.hidden=false;}
		});
		const fields=el('div','pp-match-fields',[field('测试目标',target),field('解析地址',ip),field('协议',protocol),field('端口',port),run]);
		for(const ctl of [target,ip,protocol,port]){styleControl(ctl,null);ctl.oninput=()=>result.hidden=true;}
		target.onkeydown=e=>{if(e.key==='Enter'){e.preventDefault();run.click();}};
		const box=el('section','pp-section pp-match',[el('div','pp-section-head',[el('h3','','规则测试'),device]),
			el('p','pp-muted','使用所选设备的分流与网络草稿离线预览，不访问测试地址。实际连接以日志为准。'),fields,result]);
		styleControl(device,'devices');
		device.onchange=()=>{result.hidden=true;};
		let old='';
		return {box,focus(key){device.value=key;result.hidden=true;},sync(){
			const devices=h.selected(),signature=JSON.stringify([devices,h.policy(device.value),h.network(device.value),devices.map(d=>h.predicted(d.mac))]);
			if(signature===old)return;
			old=signature;
			const current=device.value;
			device.replaceChildren(new Option('公共规则',''),...devices.map(d=>new Option(d.name||d.ip||d.mac,d.mac)));
			if(devices.some(d=>d.mac===current))device.value=current;
			result.hidden=true;
		}};
	}
});
