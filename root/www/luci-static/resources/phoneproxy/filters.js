'use strict';
'require baseclass';
'require rpc';

const candidates=rpc.declare({object:'phoneproxy',method:'candidates',params:['strategy','filter']});

return baseclass.extend({
	create(h,original,strategy){
		const {el,input,field,select,styleControl,button,icon,makeToggle}=h;
		const on=makeToggle('动态筛选成员',!!original);
		on.box.id='pp-dynamic-on';
		const text=(key,placeholder)=>{
			const c=input('filter-'+key,placeholder);
			c.value=original?.[key]||'';c.maxLength=120;return c;
		};
		const numeric=(key,label,max,scale=1)=>{
			const c=input('filter-'+key,label,'number');
			c.min=0;c.max=max;c.step=1/scale;
			if(original?.[key])c.value=original[key]/scale;
			return c;
		};
		const include=text('include','如 香港,日本');
		const exclude=text('exclude','如 到期,流量');
		const source=select('filter-source',[['','全部订阅'],...h.sources()],original?.source||'');
		if(original?.source&&!source.value)source.add(new Option('原订阅不可用',original.source,true,true));
		const types=Array.from(new Set(h.nodes().filter(n=>n.token).map(n=>n.type))).sort();
		const protocol=select('filter-protocol',[['','全部协议'],...types.map(t=>[t,t.toUpperCase()])],original?.protocol||'');
		if(original?.protocol&&!protocol.value)protocol.add(new Option(original.protocol,original.protocol,true,true));
		const delay=numeric('maxMs','不限',60000);
		const score=numeric('minScore','不限',100);
		const speed=numeric('minKbps','不限',10000,1000);
		const sort=select('filter-sort',[['source','订阅顺序'],['score','稳定优先'],['delay','低延迟优先'],['speed','高速优先']],original?.sort||'source');
		const limit=numeric('limit','4',16);limit.min=2;
		const favorite=makeToggle('只选收藏',!!original?.favorite,true);
		const udp=makeToggle('支持 UDP',!!original?.udp,true);
		const output=el('div','pp-filter-preview');
		output.setAttribute('aria-live','polite');
		const preview=button([icon('filter'),'预览成员'],'pp-secondary',()=>update());
		const grid=el('div','pp-filter-grid',[
			field('订阅来源',source),field('协议',protocol),field('包含关键词',include),field('排除关键词',exclude),
			field('最大延迟 (ms)',delay),field('最低速度 (Mbps)',speed),field('最低评分',score),field('最多选取',limit)]);
		const summary=el('p','pp-muted','多个词用逗号分开，匹配任一词。仅使用 24 小时内的测速结果，未测速的节点无法通过数值门槛。');
		const box=el('div','pp-dynamic-options',[grid,el('div','pp-row',[favorite.label,udp.label]),summary,
			el('div','pp-row',[sort,preview]),output]);
		for(const ctl of [source,protocol,include,exclude,delay,speed,score,limit,sort])styleControl(ctl,null);
		let version=0,last='',members=null;
		function read(){
			return {source:source.value,protocol:protocol.value,include:include.value.trim(),exclude:exclude.value.trim(),
				maxMs:Number(delay.value),minKbps:Math.round(Number(speed.value)*1000),minScore:Number(score.value),
				sort:sort.value,limit:strategy.value==='single'?1:Number(limit.value||4),favorite:favorite.box.checked,udp:udp.box.checked};
		}
		function clear(){
			version++;members=null;last='';output.replaceChildren();preview.disabled=false;
			preview.removeAttribute('aria-busy');
		}
		function sync(){
			const single=strategy.value==='single';
			limit.disabled=single;
			if(single)limit.value=1;
			else if(!limit.value||Number(limit.value)===1)limit.value=4;
			box.hidden=!on.box.checked;clear();
		}
		box.oninput=clear;
		async function update(){
			if(!on.box.checked)return null;
			if(![delay,speed,score,limit].every(c=>c.reportValidity()))return null;
			const f=read();
			const current=++version;
			preview.disabled=true;preview.setAttribute('aria-busy','true');
			output.replaceChildren(el('p','pp-muted','正在匹配已保存的节点…'));
			try{
				const r=await candidates(strategy.value,JSON.stringify(f));
				if(current!==version)return null;
				if(!r?.ok)throw new Error(r?.error||'无法预览，请检查筛选条件。');
				const caption=el('strong','',r.matched+' 个候选 · 选取 '+r.members.length+' 个');
				output.replaceChildren(caption);
				for(const [i,n] of r.members.entries()){
					const metrics=[n.score!=null?n.score+' 分':'',n.ms?n.ms+' ms':'',n.kbps!=null?n.kbps/1000+' Mbps':''].filter(Boolean);
					output.append(el('div','pp-group-node',[el('span','pp-order',String(i+1)),el('strong','',n.name),el('span','pp-muted',metrics.join(' · ')||n.type.toUpperCase())]));
				}
				if(!r.ready){
					output.append(el('span','pp-field-error','候选不足，请放宽条件或先测速。'));
					members=null;return null;
				}
				last=JSON.stringify([strategy.value,f]);
				members=r.members.map(x=>x.id);
				return {dynamic:f,members};
			}catch(e){output.replaceChildren(el('span','pp-field-error',e.message||'暂时无法读取候选。'));return null;}
			finally{
				if(version===current){preview.disabled=false;preview.removeAttribute('aria-busy');output.scrollIntoView({block:'nearest'});}
			}
		}
		return {label:on.label,box,enabled:()=>on.box.checked,toggle:fn=>on.box.onchange=fn,sync,
			value(){
				const f=read();
				if(!members||last!==JSON.stringify([strategy.value,f]))return null;
				return {dynamic:f,members};
			}};
	}
});
