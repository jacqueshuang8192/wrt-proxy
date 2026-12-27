'use strict';
'require baseclass';
'require rpc';

const readTraffic=rpc.declare({object:'phoneproxy',method:'traffic',params:[]});
const clock=t=>new Date(t*1000).toLocaleTimeString('zh-CN',{hour12:false});
const size=n=>{
	const unit=Math.min(4,Math.floor(Math.log(Math.max(1,n||0))/Math.log(1024)));
	return (n/Math.pow(1024,unit)).toLocaleString('zh-CN',{maximumFractionDigits:unit?1:0})+' '+['B','KiB','MiB','GiB','TiB'][unit];
};
const rate=n=>size(n)+'/s';
const svg=(tag,attrs)=>{
	const e=document.createElementNS('http://www.w3.org/2000/svg',tag);
	for(const [key,v] of Object.entries(attrs))e.setAttribute(key,String(v));
	return e;
};
return baseclass.extend({
	create(h){
		const {el,button,icon}=h;
		let tab='devices',report=null,loading=false,paused=false;
		const cards=el('div','pp-cards');
		const stats={};
		for(const [key,title,glyph] of [['downRate','实时下行','download'],['upRate','实时上行','upload'],['down','累计下行','chart'],['up','累计上行','pulse']]){
			stats[key]=el('strong','pp-metric','—');
			cards.append(el('article','pp-card pp-statistic',[el('div','pp-stat-top',[el('span','',title),icon(glyph)]),stats[key]]));
		}
		const meta=el('div','pp-muted');
		const pause=button('暂停刷新','pp-secondary',()=>{
			paused=!paused;pause.textContent=paused?'继续刷新':'暂停刷新';
			pause.setAttribute('aria-pressed',String(paused));if(!paused)refresh();
		});
		const timing=el('div','pp-section-head',[meta,pause]);
		const graph=el('div','pp-rate-chart');
		const legend=el('div','pp-graph-key',[
			el('span','',[el('i','pp-down-color'),'下行']),el('span','',[el('i','pp-up-color'),'上行'])
		]);
		const plot=el('section','pp-section pp-rate-panel',[el('div','pp-section-head',[el('h3','','实时速率'),legend]),graph]);
		const log=el('div','pp-switch-events');
		const changes=el('section','pp-section',[el('div','pp-section-head',[el('h3','','节点切换'),
			button(['出口策略',icon('chevron')],'pp-link',()=>h.visit('outlets'))]),log]);
		const tabs=el('div','pp-tabs pp-stat-tabs');
		for(const [id,label] of [['devices','按设备'],['nodes','按出口']]){
			const b=button(label,'pp-tab',()=>{tab=id;table();});
			b.dataset.metric=id;
			tabs.append(b);
		}
		const list=el('div','pp-stats-list');
		const overview=el('section','pp-section',[
			el('div','pp-section-head',[el('h3','','流量明细'),tabs]),list
		]);
		const section=el('section','pp-traffic',[timing,cards,el('div','pp-rate-grid',[plot,changes]),overview,
			el('p','pp-muted','按本次服务运行统计已接管的 TCP 和已采样的 UDP，包括规则直连。普通 DNS、未接管流量和协议开销不计入。服务重启后清零。')]);
		function table(){
			for(const b of tabs.children)b.setAttribute('aria-pressed',String(b.dataset.metric===tab));
			const byDevice=tab==='devices';
			const nodes=byDevice?Object.entries(report?.devices||{}).map(([mac,values])=>{
				const d=h.clients().find(x=>x.mac===mac);
				return {...values,mac,name:d?.name||d?.ip||'未命名设备'};
			}):[...(report?.nodes||[])];
			nodes.sort((a,b)=>(b.down+b.up)-(a.down+a.up));
			const categories=[['downRate','下行速率'],['upRate','上行速率'],['down','累计下行'],['up','累计上行'],['active','活跃连接']];
			const head=el('div','pp-stat-row pp-stat-head',[el('span','',byDevice?'设备':'出口'),...categories.map(x=>el('span','',x[1]))]);
			const items=nodes.map(n=>{
				const who=el('div','pp-condition',[el('strong','',n.name)]);
				if(n.mac){
					who.append(el('span','pp-muted',n.mac));
					who.prepend(button(icon('chevron'),'pp-link pp-stat-detail',()=>h.visit('logs',n.mac)));
					who.firstChild.setAttribute('aria-label','查看 '+n.name+' 的日志');
				}
				const cells=categories.map(([key,name])=>{
					const v=key==='active'?String(n.active):key.endsWith('Rate')?rate(n[key]):size(n[key]);
					return el('span','pp-stat-value',[el('span','pp-muted',name),v]);
				});
				return el('div','pp-stat-row',[who,...cells]);
			});
			list.replaceChildren(head,...items);
			if(!items.length)list.append(el('div','pp-no-rules','暂无流量数据。'));
		}
		function chart(samples){
			const data=samples.slice(-30);
			const peak=Math.max(1,...data.map(s=>Math.max(s.down,s.up)));
			const max=peak<4?4:Math.ceil(peak/4)*4;
			const lines=svg('svg',{viewBox:'0 0 600 164',preserveAspectRatio:'none',role:'img','aria-label':'最近 30 次速率采样，最高 '+rate(peak)});
			const x=i=>(30-data.length+i)*600/29;
			const y=n=>161-157*n/max;
			for(let i=0;i<=4;i++)lines.append(svg('line',{x1:0,x2:600,y1:y(max*i/4),y2:y(max*i/4),stroke:'var(--line)','vector-effect':'non-scaling-stroke'}));
			for(const k of ['down','up']){
				const points=data.map((r,i)=>x(i)+','+y(r[k])).join(' ');
				const color=k==='down'?'var(--speed-down)':'var(--speed-up)';
				lines.append(svg('polyline',{points,fill:'none',stroke:color,'stroke-width':2,'stroke-linejoin':'round','vector-effect':'non-scaling-stroke'}));
				if(data.length)lines.append(svg('circle',{cx:599,cy:y(data.at(-1)[k]),r:3,fill:color}));
			}
			const axis=el('div','pp-rate-axis',Array.from({length:5},(_,i)=>el('span','',rate(max*(4-i)/4))));
			const panel=el('div','pp-rate-plot',[lines]);
			for(const [i,s] of data.entries()){
				const strip=el('span','pp-rate-point');
				strip.title=clock(s.time)+' · 下行 '+rate(s.down)+' · 上行 '+rate(s.up);
				strip.style.left=(x(i)/6)+'%';
				panel.append(strip);
			}
			const span=data.length>1?data[data.length-1].time-data[0].time:0;
			graph.replaceChildren(axis,panel,el('div','pp-rate-times',[el('span','',span?'约 '+span+' 秒前':'等待采样'),el('span','','现在')]));
		}
		function draw(){
			const data=report||{total:{},samples:[],changes:[]};
			for(const [key,v] of Object.entries(stats))v.textContent=!report?'—':key.endsWith('Rate')?rate(data.total[key]):size(data.total[key]);
			meta.textContent=!report?'代理未运行或统计暂不可用。':'更新于 '+clock(data.time)+' · 活跃连接 '+data.total.active+' 条';
			chart(data.samples);table();
			log.replaceChildren();
			for(const event of data.changes){
				log.append(el('div','pp-switch-event',[
					el('div','pp-section-head',[el('strong','',event.group),el('time','pp-muted',clock(event.time))]),
					el('p','',[event.from,icon('arrow'),event.to]),el('span','pp-muted',event.reason)
				]));
			}
			if(!data.changes.length)log.append(el('div','pp-switch-empty',[icon('switchNode'),el('strong','','暂无切换记录'),
				el('p','pp-muted','故障切换和自动择优的出口变化会显示在这里。')]));
		}
		async function refresh(){
			if(loading||paused||section.hidden)return;
			loading=true;
			try{const r=await readTraffic();if(!paused)report=r?.ok?r:null;}
			catch{report=null;}
			finally{loading=false;if(!paused)draw();}
		}
		draw();
		return {section,refresh};
	}
});
