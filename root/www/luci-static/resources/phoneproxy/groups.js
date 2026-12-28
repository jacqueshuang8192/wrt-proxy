'use strict';
'require baseclass';
'require phoneproxy.filters as filters';

// Group names are display text only. Stable IDs, not labels, drive assignments.
return baseclass.extend({
	create(h) {
		const {root,el,button,input,describe,field,select,styleControl,icon,makeToggle}=h;
		let signature='';
		const add=button([icon('plus'),'新增代理组'],'pp-primary pp-group-add',()=>edit(null));
		const sync=button([icon('reload'),'同步动态组'],'pp-secondary',async()=>{
			sync.disabled=true;
			try{await h.syncGroups();}
			catch(e){h.notice(e.message||'同步失败，已保留原成员。',true);}
			finally{sync.disabled=h.readonly;}
		});
		const header=el('div','pp-section-head',[el('h3','','我的代理组'),el('div','pp-row',[sync,add])]);
		const autoNote=el('p','pp-muted pp-auto-note');
		const list=el('div','pp-group-list');
		const section=el('section','pp-groups',[
			el('div','pp-section pp-group-wrap',[header,
				el('p','pp-muted','给设备或网站指定代理组。未被引用的组保留配置，不会发起健康检查。'),autoNote,list]),
			el('div','pp-group-links',[
				button([icon('devices'),'为设备分配代理组',icon('chevron')],'pp-secondary',()=>h.visit('outlets')),
				button([icon('route'),'为网站指定出口',icon('chevron')],'pp-secondary',()=>h.visit('routing'))
			])
		]);
		const action=(name,glyph,fn)=>describe(button(icon(glyph),'pp-icon-button',fn),name);
		function references(id){
			const plan=h.plan(),policies=h.policies();
			const devices=Object.values(plan.assignments).filter(value=>value===id).length;
			const rules=policies.reduce((sum,r)=>sum+r.items.filter(row=>row.target===id).length+Number(r.fallbackTarget===id),0);
			return {devices,rules};
		}
		function remove(g){
			const refs=references(g.id);
			if(refs.devices||refs.rules){
				h.notice('请先更改引用「'+g.name+'」的 '+refs.devices+' 台设备和 '+refs.rules+' 条规则。',true);
				return;
			}
			h.confirm('删除代理组',el('p','pp-muted','删除「'+g.name+'」只会移除分组，成员节点仍保存在订阅库。'),'删除分组',async()=>{
				h.commit(h.plan().groups.filter(x=>x.id!==g.id));
			});
		}
		function draw(){
			const plan=h.plan();
			const health=h.status()?.group?.groups||[];
			const report=h.status()?.dynamic;
			sync.hidden=autoNote.hidden=!plan.groups.some(g=>g.dynamic);
			autoNote.textContent=report?.error||'订阅或测速变化后，运行中的插件会重新筛选。候选不足时保留旧成员。';
			const nodes=h.nodes();
			const key=JSON.stringify([plan.groups,plan.assignments,h.policies(),health,report,nodes.map(n=>[n.id,n.name])]);
			if(key===signature)return;
			signature=key;
			add.disabled=h.readonly||plan.groups.length>=16||!nodes.length;
			list.replaceChildren();
			if(!plan.groups.length){
				const text=nodes.length?'创建一个组，按优先级、延迟或负载选择节点。':'先在「节点与订阅」中保存节点，再创建代理组。';
				const empty=el('div','pp-empty',[icon('panels'),el('strong','','还没有自定义代理组'),el('p','pp-muted',text)]);
				if(!nodes.length)empty.append(button('管理节点','pp-secondary',()=>h.visit('nodes')));
				list.append(empty);return;
			}
			for(const group of plan.groups){
				const refs=references(group.id);
				const live=health.find(row=>row.id===group.id);
				const summary=el('div','pp-group-title',[
					el('span','pp-avatar',icon('panels')),
					el('div','pp-condition',[el('strong','',group.name),
						el('span','pp-muted',(group.dynamic?'动态 · ':'')+h.strategyName(group.strategy)+' · '+group.members.length+' 个成员')]),
					el('div','pp-rule-ops',[
						action('编辑 '+group.name,'edit',()=>edit(group)),action('删除 '+group.name,'trash',()=>remove(group))
					])
				]);
				const members=el('div','pp-group-members');
				for(const [i,id] of group.members.entries()){
					const n=nodes.find(x=>x.id===id),s=live?.members?.find(x=>x.id===id);
					const status=el('span','pp-health',s?.current?'当前使用':s?.alive===false?'不可用':s?.delay?s.delay+' ms':'');
					status.dataset.grade=s?.alive===false?'bad':s?.current||s?.delay?'ok':'';
					members.append(el('div','pp-group-node',[el('span','pp-order',String(i+1)),el('span','',n?.name||'无可用配置'),status]));
				}
				const state=group.dynamic&&report?.held?.includes(group.id)?'候选不足 · 保留原成员':live?.loaded?'已加载':refs.devices||refs.rules?'未加载':'待分配';
				const footer=el('div','pp-group-meta',[el('span','',state),
					el('span','',refs.devices+' 台设备 · '+refs.rules+' 条规则')]);
				const card=el('article','pp-group-card',[summary,members,footer]);
				card.dataset.group=group.id;list.append(card);
			}
		}
		function edit(original){
			if(h.readonly)return;
			const nodes=h.nodes(), plan=h.plan();
			let picked=original?[...original.members]:[];
			const d=E('dialog',{'class':'pp-rebind-dialog pp-group-dialog','aria-labelledby':'pp-group-title'});
			const close=()=>d.close();
			const title=el('h3','',original?'编辑代理组':'新增代理组');
			title.id='pp-group-title';
			const name=input('group-name','例如 视频加速');name.value=original?.name||'';name.maxLength=36;
			const strategy=select('group-strategy',h.choices,original?.strategy||'fallback');
			const interval=select('group-interval',h.intervals,String(original?.interval??120));
			const tolerance=select('group-tolerance',h.tolerances,String(original?.tolerance??80));
			const dynamic=filters.create(h,original?.dynamic,strategy);
			const gap=field('切换阈值',tolerance,'较快节点至少快这么多才切换，减少频繁变更出口。');
			const note=el('p','pp-muted');
			const search=input('group-search','筛选名称、协议或订阅','search');
			describe(search,'搜索组成员');
			const header=el('strong','','添加节点');
			const available=el('div','pp-group-available');
			const ordered=el('div','pp-group-chosen');
			const error=el('div','pp-field-error');error.setAttribute('role','alert');
			function order(){
				ordered.replaceChildren();
				header.textContent='组成员 · '+picked.length+' / '+(strategy.value==='single'?1:16);
				for(const [i,id] of picked.entries()){
					const move=by=>{
						const into=i+by;
						if(into<0||into>=picked.length)return;
						picked.splice(i,1);picked.splice(into,0,id);order();
						ordered.children[into]?.scrollIntoView({block:'nearest'});
					};
					const n=nodes.find(x=>x.id===id);
					const up=action('上移成员 '+(i+1),'arrowUp',()=>move(-1));
					const down=action('下移成员 '+(i+1),'arrowDown',()=>move(1));
					up.disabled=!i;down.disabled=i===picked.length-1;
					ordered.append(el('div','pp-group-node',[
						el('span','pp-order',String(i+1)),el('strong','',n?.name||'节点已移除'),
						el('div','pp-rule-ops',[up,down,action('移除成员 '+(i+1),'close',()=>{
							picked.splice(i,1);order();filter();
						})])
					]));
				}
				ordered.hidden=!picked.length;
			}
			function filter(){
				available.replaceChildren();
				const needle=search.value.toLowerCase().trim();
				for(const n of nodes){
					if(!(n.name+' '+n.type+' '+n.source).toLowerCase().includes(needle))continue;
					const row=makeToggle(n.name,picked.includes(n.id),true);
					row.label.append(el('span','pp-muted',n.type.toUpperCase()+(n.test?.ms?' · '+n.test.ms+' ms':'')));
					row.box.onchange=()=>{
						if(row.box.checked&&picked.length>=(strategy.value==='single'?1:16)){
							row.box.checked=false;error.textContent='已到达此模式的成员上限。';return;
						}
						if(row.box.checked)picked.push(n.id);else picked=picked.filter(id=>id!==n.id);
						order();error.textContent='';
					};
					available.append(row.label);
				}
				if(!available.childElementCount)available.append(el('p','pp-muted','没有匹配的节点。'));
			}
			function update(){
				dynamic.sync();
				manual.hidden=dynamic.enabled();
				const single=strategy.value==='single';
				interval.disabled=single;
				gap.hidden=strategy.value!=='url-test';
				note.textContent=single?'固定使用一个节点。':h.choices.find(x=>x[0]===strategy.value)[2]+'。至少选两个成员。';
				error.textContent='';order();
			}
			const save=button(original?'更新分组':'创建分组','pp-primary',()=>{
				const text=name.value.trim();
				const fail=msg=>{error.textContent=msg;error.scrollIntoView({block:'nearest'});};
				if(!text||text.includes('://')||plan.groups.some(g=>g.id!==original?.id&&g.name.toLowerCase()===text.toLowerCase()))
					return fail('请输入不重复的分组名称。');
				const selection=dynamic.enabled()?dynamic.value():null;
				if(dynamic.enabled()&&!selection)return fail('请先预览成员，确认有足够的候选节点。');
				if(!selection&&(strategy.value==='single'?picked.length!==1:picked.length<2))
					return fail(strategy.value==='single'?'单节点模式只选一个成员。':'请选择至少两个节点。');
				const id=original?.id||'group-'+h.newId();
				const next={id,name:text,strategy:strategy.value,interval:Number(interval.value),tolerance:Number(tolerance.value),members:picked,...selection};
				close();
				h.commit(original?plan.groups.map(g=>g.id===id?next:g):[...plan.groups,next]);
			});
			const manual=el('div','pp-group-manual',[el('div','pp-group-search',[header,search]),available,ordered]);
			const body=el('div','pp-group-body',[field('分组名称',name),
				el('div','pp-outlet-options',[field('选择策略',strategy),field('检查间隔',interval)]),note,gap,
				dynamic.label,dynamic.box,manual,error]);
			d.append(el('div','pp-section-head',[title,action('关闭','close',close)]),body,
				el('div','pp-row',[button('取消','pp-secondary',close),save]));
			root.append(d);
			for(const c of [name,strategy,interval,tolerance,search])styleControl(c,c===search?'search':null);
			search.oninput=filter;strategy.onchange=update;dynamic.toggle(update);update();filter();
			d.addEventListener('keydown',e=>{if(e.key==='Escape'&&!e.isComposing){e.preventDefault();close();}});
			d.addEventListener('close',()=>d.remove(),{once:true});
			d.showModal();name.focus();
		}
		return {section,draw};
	}
});
