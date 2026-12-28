'use strict';
'require baseclass';
'require rpc';

const manage=rpc.declare({object:'phoneproxy',method:'manage',params:['id','op','label','token','batch','skip','hours','allowHttp']});
const periods=[['0','仅手动更新'],['6','每 6 小时'],['12','每 12 小时'],['24','每天'],['48','每两天'],['168','每周']];
const bytes=n=>{
	if(n==null)return '未提供';
	let size=n,i=0;
	while(size>=1024&&i<5){size/=1024;i++;}
	return size.toLocaleString('zh-CN',{maximumFractionDigits:2})+' '+['B','KiB','MiB','GiB','TiB','PiB'][i];
};
const day=ts=>new Date(ts*1000).toLocaleDateString('zh-CN');
const changes=d=>'新增 '+d.added+' · 变更 '+d.changed+' · 移除 '+d.removed;

return baseclass.extend({
	create(h){
		const {el,icon,button,describe,select,styleControl,field,makeToggle,dialog,replaceLocal,stamp}=h;
		const schedule=button([icon('clock'),'定时更新'],'pp-link',configure);
		const label=el('span','pp-muted');
		const info=el('div','pp-feed-schedule',[label,schedule]);
		const dedup=button('检查重复','pp-secondary',duplicates);
		const favorites=describe(button(icon('star'),'pp-secondary pp-star-filter',()=>{
			favorites.setAttribute('aria-pressed',String(!starred()));h.draw();
		}),'只显示收藏');
		favorites.setAttribute('aria-pressed','false');
		function starred(){return favorites.getAttribute('aria-pressed')==='true';}
		function sync(){
			const feed=h.feed(),meta=feed?.source;
			info.hidden=!meta||h.adding();
			schedule.disabled=dedup.disabled=h.disabled();
			if(!meta)return;
			const q=meta.quota;
			const parts=[];
			if(q?.total)parts.push('已用 '+bytes((q.upload||0)+(q.download||0))+' / '+bytes(q.total));
			if(q?.expire)parts.push(day(q.expire)+(q.expire*1000<Date.now()?' 已到期':' 到期'));
			if(meta.hours)parts.push('计划 '+stamp(meta.nextUpdate)+' 更新');
			else parts.push('仅手动更新');
			if(meta.diff)parts.push(changes(meta.diff));
			if(meta.lastAttempt?.error)parts.push('上次拉取失败 · '+meta.lastAttempt.error);
			label.textContent=parts.join('   ·   ');
			schedule.replaceChildren(icon('clock'),meta.hours?'更新计划':'定时更新');
		}
		function configure(){
			const feed=h.feed();
			if(!feed||h.disabled())return;
			const plain=feed.source.scheme==='http';
			const interval=select('schedule',periods,String(feed.source.hours||0));
			const consent=makeToggle('允许此订阅按计划通过明文 HTTP 拉取',false,true);
			const warn=el('div','pp-http-warning',[el('p','','链接和节点信息会以明文传输，可能被截取或篡改。'),consent.label]);
			const body=el('div','pp-schedule-form',[field('更新频率',interval),warn,el('p','pp-muted',
				'独立保存，插件运行时生效。按上次更新时间计算，到期后自动更新本地列表和动态组。固定节点与当前主节点保留原配置。失败一小时后重试。')]);
			styleControl(interval,'clock');
			interval.onchange=()=>warn.hidden=!plain||interval.value==='0';
			interval.onchange();
			dialog('订阅更新计划',body,'保存计划',async()=>{
				if(!warn.hidden&&!consent.box.checked)throw new Error('请确认定时 HTTP 拉取，或选择仅手动更新。');
				const r=await manage(feed.source.id,'schedule','',feed.token,'','[]',Number(interval.value),!warn.hidden&&consent.box.checked);
				if(!r?.ok)throw new Error(r?.error);
				feed.source=r.feeds.find(s=>s.id===feed.source.id)||feed.source;
				sync();h.tell(interval.value==='0'?'已关闭定时更新。':'已保存该订阅的更新计划。');
			});
		}
		async function update(feed,preview){
			const d=preview.delta;
			const body=el('div','pp-change-summary',[el('strong','',changes(d)),el('p','pp-muted','更新后共 '+d.total+' 个节点，跳过 '+d.skipped+' 项。')]);
			if(d.affected||d.stars)body.append(el('p','pp-profile-warning','涉及 '+d.affected+' 个已引用节点和 '+d.stars+' 个收藏。已绑定的出口会保留原配置，变更的收藏需重新确认。'));
			for(const change of d.examples||[]){
				body.append(el('div','pp-change-row',[el('span','pp-muted',({added:'新增',changed:'同名变更',removed:'移除'})[change.kind]),el('span','',change.name)]));
			}
			body.append(el('p','pp-muted','以上最多展示 8 项。确认后更新此订阅及其动态组，不会再次下载。预览保留 15 分钟。'));
			let saved=false;
			const dlog=dialog('检查订阅更新',body,'确认更新',async()=>{
				await replaceLocal(feed,'commit','',preview.candidate);
				saved=true;
				h.tell('已更新订阅。'+changes(d));h.refresh();
			});
			dlog.addEventListener('close',()=>{
				if(!saved)manage(feed.source.id,'cancel',preview.candidate,feed.token,'','[]',0,false).catch(()=>{});
			},{once:true});
		}
		async function duplicates(){
			const feed=h.feed();
			if(!feed||h.disabled())return;
			dedup.disabled=true;
			try{
				const r=await manage(feed.source.id,'duplicates','',feed.token,'',JSON.stringify(h.protectedIds()),0,false);
				if(!r?.ok)throw new Error(r?.error);
				if(!r.changed){h.tell('未发现可移除的重复节点。收藏、已引用节点和每个订阅的最后一个节点会保留。');return;}
				const body=el('div','pp-change-summary',[el('p','pp-muted','对比全部订阅，当前列表有 '+r.changed+' 个重复项。仅忽略显示名称，连接参数和凭据必须完全相同。')]);
				for(const n of feed.nodes.filter(n=>r.ids.includes(n.id)))body.append(el('div','pp-change-row',[el('span','pp-muted',n.type.toUpperCase()),el('span','',n.name)]));
				dialog('确认重复节点',body,'移入回收站',async()=>{
					const count=await replaceLocal(feed,'dedup','',JSON.stringify(r.ids));h.refresh();
					h.tell('已将 '+count+' 个重复节点移入回收站，可随时恢复。');
				});
			}catch(e){h.tell(e.message||'检查重复失败。',true);}
			finally{dedup.disabled=h.disabled();}
		}
		function recover(){
			const feed=h.feed();
			if(!feed||h.disabled())return;
			const body=el('div','pp-change-summary');
			const box=dialog('回收站',body,'全部恢复',async()=>{
				const n=await replaceLocal(feed,'restore');h.refresh();h.tell('已恢复 '+n+' 个节点。');
			});
			for(const n of feed.trash||[]){
				const recover=button('恢复','pp-secondary',async()=>{
					recover.disabled=true;
					try{await replaceLocal(feed,'recover','',n.id);box.close();h.refresh();h.tell('已恢复 '+n.name+'。');}
					catch(e){box.querySelector('.pp-field-error').textContent=e.message||'恢复失败。';recover.disabled=false;}
				});
				body.append(el('div','pp-change-row',[el('div','pp-condition',[el('strong','',n.name),el('span','pp-muted',n.type.toUpperCase())]),recover]));
			}
		}
		function star(n){
			const b=describe(button(icon('star'),'pp-icon-button pp-star',async()=>{
				const feed=h.feed();b.disabled=true;
				try{
					const r=await manage(feed.source.id,'favorite',n.id,feed.token,'','[]',0,false);
					if(!r.ok)throw new Error(r.error);
					n.favorite=!n.favorite;h.draw();
				}catch(e){h.tell(e.message||'收藏操作失败。',true);}
				finally{b.disabled=h.disabled();}
			}),(n.favorite?'取消收藏 ':'收藏 ')+n.name);
			b.disabled=h.disabled();b.setAttribute('aria-pressed',String(!!n.favorite));
			return b;
		}
		function score(t){
			if(t?.score==null)return el('span','pp-muted pp-score','未评分');
			const b=button([el('strong','',t.score+' 分'),el('small','pp-muted',t.samples+' 次 · '+t.successRate+'%')],'pp-link pp-score',()=>{
				const body=el('div','pp-change-summary',[
					el('strong','',t.score+' / 100'),
					el('p','pp-muted','本次开机后最近 '+t.samples+' 次完成的测试，成功率 '+t.successRate+'%。'+(t.samples<3?'样本较少，建议再测几次。':'')),
					el('p','pp-muted','平均延迟 '+(t.meanMs==null?'尚无数据':t.meanMs+' ms')+'，平均波动 '+(t.variation==null?'尚无数据':t.variation+' ms')+'。'),
					el('p','pp-muted','成功率占 60 分，平均延迟占 25 分，波动占 15 分。仅保留最近 20 次，重启路由器后清空。')
				]);
				const d=dialog('节点稳定性',body,'知道了',async()=>{});
				d.querySelector('.pp-row .pp-secondary').hidden=true;
			});
			b.title='查看评分依据';return b;
		}
		return {info,sync,update,star,score,dedup,starred,favorites,recover};
	}
});
