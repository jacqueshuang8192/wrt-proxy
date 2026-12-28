'use strict';
'require baseclass';
'require rpc';

const diagnose=rpc.declare({object:'phoneproxy',method:'diagnose',params:['mac','active']});
const states={ok:['circleCheck','通过'],warn:['alert','需关注'],error:['alert','异常'],info:['info','说明'],skip:['info','已跳过']};

return baseclass.extend({
	create(h){
		const {el,icon,button,describe,styleControl,select,makeToggle}=h;
		const picker=describe(select('diagnosis-device',[],''),'选择已保存的设备');
		const active=makeToggle('同时测试 DNS 与双栈 HTTPS',false,true);
		const result=el('div','pp-diagnosis-list');
		const header=el('h3','','检查结果');
		const time=el('span','pp-muted');
		const note=el('div','pp-muted','仅检查已保存的设置和最近连接。主动测试会向 Cloudflare 发起请求，结果单独显示。');
		const logs=button(['查看设备日志',icon('chevron')],'pp-link',()=>h.visit('logs',picker.value));
		let version='',pending=false;
		const run=button([icon('pulse'),'开始诊断'],'pp-primary',async()=>{
			if(pending||!picker.value||h.readonly)return;
			pending=picker.disabled=run.disabled=true;
			active.box.disabled=true;
			run.replaceChildren(icon('loader'),'正在检查…');
			run.setAttribute('aria-busy','true');
			const mac=picker.value;
			try{
				const r=await diagnose(mac,active.box.checked);
				if(!r?.ok)throw new Error(r?.error||'诊断未完成，请重试。');
				if(picker.value!==mac||h.saved().revision!==r.revision)return;
				result.replaceChildren();
				const warnings=r.items.filter(x=>x.state==='warn'||x.state==='error').length;
				header.textContent=r.items.length+' 项检查 · '+(warnings?warnings+' 项需关注':'未发现异常');
				time.textContent=new Date(r.time*1000).toLocaleTimeString('zh-CN');
				for(const [index,item] of r.items.entries()){
					if(r.active&&index===r.items.length-4)result.append(el('div','pp-check-separator','路由器主动测试 · 通过当前策略入口发起，无法证明手机实际出口'));
					const [glyph,state]=states[item.state]||states.info;
					const desc=el('div','pp-condition',[el('strong','',item.label),el('span','pp-muted',item.detail)]);
					if(item.action)desc.append(el('span','pp-advice',item.action));
					const row=el('div','pp-check-result',[icon(glyph),desc,el('span','pp-check-caption',state)]);
					row.dataset.level=item.state;result.append(row);
				}
			}catch(e){empty(e.message||'读取失败，请重试。');}
			finally{
				pending=false;
				active.box.disabled=h.readonly;
				run.replaceChildren(icon('pulse'),'重新诊断');run.removeAttribute('aria-busy');
				sync();
			}
		});
		const section=el('section','pp-diagnose',[
			el('div','pp-section pp-diagnose-options',[el('div','pp-row',[picker,run]),active.label,note]),
			el('div','pp-section pp-diagnose-report',[el('div','pp-section-head',[header,time]),result,logs])]);
		styleControl(picker,'phone');
		result.setAttribute('aria-live','polite');
		function empty(text){
			time.textContent='';header.textContent='检查结果';
			result.replaceChildren(el('div','pp-empty',[icon('pulse'),el('span','',text||(!picker.value?'请先选择设备并保存。':'在手机上打开网页后开始诊断，可检查是否有真实的代理回传。'))]));
		}
		picker.onchange=()=>empty();
		function sync(mac){
			const cfg=h.saved(),list=h.list();
			const choices=cfg.macs.map(key=>{
				const d=list.find(v=>v.mac===key);
				return [key,(cfg.profiles?.[key]?.alias||d?.name||d?.ip||'设备')+' · '+key];
			});
			const signature=JSON.stringify([cfg.revision,choices]);
			const requested=cfg.macs.includes(mac)?mac:picker.value;
			if(version!==signature||requested!==picker.value){
				version=signature;
				picker.replaceChildren(...choices.map(([value,name])=>new Option(name,value)));
				if(cfg.macs.includes(requested))picker.value=requested;
				empty();
			}
			picker.disabled=pending||!picker.value;
			run.disabled=pending||!picker.value||h.readonly;
			logs.hidden=!picker.value;
		}
		return {section,sync};
	}
});
