'use strict';
'require baseclass';

// A convenience editor for existing ordered GeoSite rules. Never infer
// Android package names, inspect app payloads, or create a parallel rule list.
const catalog=[
	['AI 服务',[['openai','ChatGPT / OpenAI'],['anthropic','Claude'],['google-gemini','Gemini'],['perplexity','Perplexity'],['xai','Grok'],['deepseek','DeepSeek']]],
	['影音娱乐',[['youtube','YouTube'],['netflix','Netflix'],['disney','Disney+'],['spotify','Spotify'],['tiktok','TikTok'],['twitch','Twitch'],['bilibili','哔哩哔哩'],['douyin','抖音']]],
	['社交通讯',[['telegram','Telegram'],['whatsapp','WhatsApp'],['discord','Discord'],['twitter','X / Twitter'],['instagram','Instagram'],['facebook','Facebook'],['reddit','Reddit'],['line','LINE'],['xiaohongshu','小红书']]],
	['工作效率',[['github','GitHub'],['notion','Notion'],['figma','Figma'],['zoom','Zoom'],['onedrive','OneDrive'],['dropbox','Dropbox'],['adobe','Adobe']]],
	['游戏',[['steam','Steam'],['playstation','PlayStation'],['epicgames','Epic Games']]],
	['平台服务',[['google','Google'],['google-play','Google Play'],['apple','Apple'],['microsoft','Microsoft'],['amazon','Amazon'],['speedtest','Speedtest'],['category-ads-all','广告与跟踪']]]
];
const actions=[['auto','跟随后续规则'],['proxy','使用设备出口'],['direct','直连'],['reject','拒绝'],['target','指定出口…']];

return baseclass.extend({
	create(h,geo){
		const {el,icon,button,select,describe,styleControl,input}=h;
		const scope=describe(select('app-scope',[],''),'应用分流范围');
		const settings=button([icon('devices'),'设备策略'],'pp-link',()=>h.visit('profiles',h.scope()));
		const search=describe(input('app-search','搜索应用或分类','search'),'搜索应用');
		const category=describe(select('app-category',[['','全部分类'],['enabled','已配置'],...catalog.map(([name])=>[name,name])],''),'应用分类');
		const list=el('div','pp-app-list');
		const caption=el('p','pp-muted');
		const total=el('span','pp-count');
		const link=button(['查看规则顺序',icon('chevron')],'pp-link',()=>h.visit('routing',h.scope()));
		const enable=button('切换为规则代理','pp-secondary',()=>h.enable());
		const section=el('section','pp-apps',[
			el('div','pp-rule-context',[scope,settings]),
			el('div','pp-section pp-app-content',[
				el('div','pp-section-head',[el('div','pp-row',[el('h3','','应用目录'),total]),link]),
				el('div','pp-app-tools',[search,category]),el('div','pp-app-explain',[caption,enable]),list])]);
		styleControl(scope,'devices');styleControl(search,'search');styleControl(category,'filter');
		let signature='';
		scope.onchange=()=>h.focus(scope.value);
		search.oninput=category.onchange=()=>sync(true);
		const sources=catalog.flatMap(([category,items])=>items.map(([id,name])=>({id,name,category}))).filter(a=>geo?.geosite?.includes(a.id));
		function sync(force=false){
			const policy=h.draft(),options=h.scopes(),key=h.scope(),choices=h.exits.selectionOptions();
			const version=JSON.stringify([key,options,policy,choices]);
			if(!force&&version===signature)return;
			signature=version;
			scope.replaceChildren(...options.map(([k,n])=>new Option(n,k)));scope.value=key;
			const keyword=search.value.toLowerCase().trim(),filter=category.value;
			const global=policy.mode!=='rule';
			enable.hidden=!global;
			caption.textContent=global?'当前为全局代理，切换为规则代理后才会匹配应用。':'按 GeoSite 域名匹配。新规则排在顶部，已有规则保留顺序。更早命中的规则优先。';
			list.replaceChildren();
			let shown=0;
			for(const app of sources){
				const index=policy.items.findIndex(i=>i.enabled&&i.kind==='GEOSITE'&&i.value===app.id);
				const item=policy.items[index];
				if(filter==='enabled'?!item:filter&&filter!==app.category)continue;
				if(keyword&&!(app.name+' '+app.id+' '+app.category).toLowerCase().includes(keyword))continue;
				shown++;
				const value=item?.target?'target':item?.action||'auto';
				const choice=describe(select('app-'+app.id,actions,value),app.name+' 处理方式');
				choice.disabled=global;
				const summary=el('div','pp-condition',[el('strong','',app.name),el('span','pp-muted',app.category+' · '+app.id)]);
				const order=el('span','pp-app-position',item?'第 '+(index+1)+' 条':'未单独配置');
				const control=el('div','pp-app-choice',[choice]);
				const row=el('div','pp-app-row',[summary,order,control]);
				row.dataset.app=app.id;
				if(item?.target){
					const edit=button([h.exits.targetName(item.target),icon('chevron')],'pp-link pp-app-target',()=>choose());
					edit.disabled=global;
					control.append(edit);
				}
				function choose(){
					choice.value=value;
					const outlet=select('app-exit',[['','选择节点或代理组']],'');
					h.exits.addChoices(outlet);outlet.value=item?.target||'';
					const dialog=h.dialog('为 '+app.name+' 指定出口');
					const ok=button('设置出口','pp-primary',()=>{
						if(!outlet.value)return;
						dialog.close();h.set(app.id,'proxy',outlet.value);
					});
					ok.disabled=!outlet.value;
					outlet.onchange=()=>ok.disabled=!outlet.value;
					dialog.append(h.field('指定出口',outlet,'该规则优先于设备默认出口。'),
						el('div','pp-row',[button('取消','pp-secondary',()=>dialog.close()),ok]));
					styleControl(outlet,'node');dialog.showModal();outlet.focus();
				}
				choice.onchange=()=>{
					if(choice.value==='target'){choose();return;}
					h.set(app.id,choice.value,'');
				};
				styleControl(choice,null);
				list.append(row);
			}
			if(!shown)list.append(el('div','pp-empty',[icon('search'),'没有匹配的应用。']));
			total.textContent=shown+' 项';
		}
		return {section,sync};
	}
});
