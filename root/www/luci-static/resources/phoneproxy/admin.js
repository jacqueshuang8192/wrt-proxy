'use strict';
'require baseclass';

// Single LuCI view with a private style tree. Avoid touching the router
// theme and retain unsaved form controls while changing work areas.
return baseclass.extend({
	create(h) {
		const {el,button,describe,icon,root,state,coreState,stop,logCount,tracker,
			left,right,settings,stack,advanced,coreNote,footer,actions,error} = h;
		const host=E('div',{'class':'phoneproxy-host'});
		const tree=host.attachShadow({mode:'open'});
		const navItems=[
			['home','grid','运行概览','查看所选设备的实际回传和最近连接。'],
			['traffic','chart','流量监控','查看设备、节点的实时速率和代理组切换记录。'],
			['devices','devices','设备管理','按 Wi-Fi 地址选择设备。未选中的设备保持原有网络。'],
			['profiles','phone','设备策略','为每台设备单独设置分流、出口、DNS 和 UDP。'],
			['nodes','node','节点与订阅','拉取订阅、导入配置或手动填写代理。'],
			['tailscale','mesh','Tailscale','通过 Exit Node 为所选设备转发公网流量。'],
			['outlets','switchNode','出口策略','设置默认模式，也可以为每台设备单独选择节点或代理组。'],
			['groups','panels','代理组','创建可复用的代理组，在设备或网站规则中选择。'],
			['routing','route','分流规则','为已选设备设置代理模式、匹配条件和出口。'],
			['apps','apps','应用分流','按服务域名选择直连、拒绝或指定出口。'],
			['diagnose','diagnose','网络诊断','针对一台已保存的设备，检查接入、策略和实际回传。'],
			['logs','pulse','连接日志','查看设备发起的请求、实际收发字节和结果。'],
			['network','settings','网络设置','设置入站网桥、UDP、DNS 和断线保护。']
		];
		const mobile=matchMedia('(max-width: 820px)');
		const automatic=matchMedia('(prefers-color-scheme: dark)');
		const store=(key,value)=>{
			try { if(value!=null) localStorage.setItem('phoneproxy.'+key,value);
				else return localStorage.getItem('phoneproxy.'+key); } catch {}
		};
		let page='home', dirty=false, collapsed=store('collapsed')==='1';
		const drawer=el('aside','pp-sidebar');
		const nav=el('nav','pp-side-nav');
		nav.setAttribute('aria-label','手机代理导航');
		const closeMenu=describe(button(icon('close'),'pp-square-button pp-menu-close',()=>showMenu(false)),'关闭菜单');
		const mark=el('div','pp-logo',icon('panels'));
		const brand=button([mark,el('span','pp-brand-name',[el('strong','','PhoneProxy'),el('span','','手机代理')])],
			'pp-brand',()=>visit('home'));
		brand.setAttribute('aria-label','手机代理首页');
		const navMap={};
		for(const [key,glyph,name] of navItems) {
			if(['home','devices','routing','diagnose'].includes(key))nav.append(el('span','pp-side-label',({home:'工作区',devices:'设备与出口',routing:'分流',diagnose:'诊断与设置'})[key]));
			const item=button([icon(glyph),el('span','',name)],'pp-menu-item',()=>visit(key));
			describe(item,name);
			item.dataset.page=key;
			if(key==='logs')item.append(logCount);
			navMap[key]=item;nav.append(item);
		}
		const exit=E('a',{'class':'pp-menu-item pp-exit',href:L.url('admin/status/overview'),title:'返回 LuCI'},[icon('back'),el('span','','返回 LuCI')]);
		const version=el('div','pp-profile',[el('span','pp-cpu',icon('cpu')),
			el('div','pp-build',[el('strong','','OpenWrt'),coreState])]);
		drawer.append(el('div','pp-sidebar-top',[brand,closeMenu]),nav,exit,version);
		const curtain=button('','pp-scrim',()=>showMenu(false));
		curtain.setAttribute('aria-label','收起菜单');
		const section=el('div','pp-content');
		const menuBtn=describe(button(icon('panel'),'pp-square-button',()=>{
			if(mobile.matches) showMenu(!root.classList.contains('menu-open'));
			else {collapsed=!collapsed;store('collapsed',collapsed?'1':'0');layout();}
		}),'切换侧栏');
		const crumb=el('span','pp-crumb');
		const home=button('手机代理','pp-crumb-home',()=>visit('home'));
		const lookup=button([icon('search'),el('span','','搜索功能或设备'),el('kbd','',/Mac|iPhone|iPad/.test(navigator.platform)?'⌘ K':'Ctrl K')],
			'pp-lookup',()=>command());
		lookup.setAttribute('aria-label','搜索功能或设备');
		const themeButton=button('','pp-square-button',()=>applyTheme(root.dataset.scheme==='dark'?'light':'dark',true));
		function applyTheme(value,persist){
			root.dataset.scheme=value;
			if(persist)store('theme',value);
			themeButton.replaceChildren(icon(value==='dark'?'sun':'moon'));
			describe(themeButton,value==='dark'?'切换浅色模式':'切换深色模式');
		}
		applyTheme(store('theme')|| (automatic.matches?'dark':'light'));
		const bar=el('div','pp-topbar',[menuBtn,el('span','pp-separator'),home,icon('chevron'),crumb,lookup,themeButton]);
		const title=el('h1','pp-page-title');
		const description=el('p','pp-page-description');
		const go=button('','pp-primary',()=>{
			const config=h.saved();
			if(!config.macs.length) visit('devices');
			else if(!config.node) visit('nodes');
			else if(dirty) visit('nodes');
			else h.enable();
		});
		const rightControls=el('div','pp-header-actions',[tracker.run,stop,go]);
		const heading=el('div','pp-header',[
			el('div','pp-title',[el('div','pp-heading-line',[title,state]),description]),rightControls
		]);
		const explain=el('div','pp-aside-card');
		const aside=el('aside','pp-config-aside',[explain]);
		const next=button(['设置节点',icon('arrow')],'pp-secondary',()=>visit('nodes'));
		const selectedMenu=button([icon('devices'),'管理设备'],'pp-link',()=>visit('devices'));
		const logs=button(['查看连接日志',icon('arrow')],'pp-link',()=>visit('logs'));
		const main=el('main','pp-main',[heading,tracker.result,coreNote,tracker.overview,settings,tracker.logView,h.traffic.section,footer]);
		stack.append(aside);
		section.append(bar,main);
		const dialog=E('dialog',{'class':'pp-command','aria-label':'搜索导航'});
		const query=E('input',{type:'search',placeholder:'搜索页面、功能或设备…',autocomplete:'off','aria-label':'搜索页面、功能或设备'});
		const opts=el('div','pp-results-list');
		const esc=button('Esc','pp-escape',()=>dialog.close());
		dialog.append(el('div','pp-command-input',[icon('search'),query,esc]),opts);
		let cursor=0,found=[];
		function command(){
			query.value='';fillChoices();
			if(!dialog.open)dialog.showModal();
			query.focus();
		}
		function fillChoices(){
			const needle=query.value.trim().toLowerCase();
			let choices=navItems.map(([id,glyph,label,help])=>({glyph,label,help,fn:()=>visit(id)}));
			choices.push(...h.clients().map(d=>({glyph:'devices',label:d.name || d.ip || d.mac,
				help:d.mac+' '+(d.ip||''),fn:()=>{visit('devices');h.findDevice(d.mac);}})));
			choices=choices.filter(v=>(v.label+' '+v.help).toLowerCase().includes(needle)).slice(0,40);
			opts.replaceChildren();cursor=0;
			found=choices.map(c=>{
				const b=button([icon(c.glyph),el('span','',c.label),el('span','pp-result-hint',c.help)],
					'pp-option',()=>{dialog.close();c.fn();});
				opts.append(b);
				return b;
			});
			if(!found.length)opts.append(el('p','pp-muted','没有匹配的结果'));
			else found[0].classList.add('is-active');
		}
		query.oninput=fillChoices;
		dialog.addEventListener('keydown',e=>{
			if(!found.length)return;
			if(!e.isComposing&&e.key==='Enter'&&tree.activeElement===query){e.preventDefault();found[cursor].click();}
			if(!['ArrowUp','ArrowDown'].includes(e.key))return;
			e.preventDefault();found[cursor].classList.remove('is-active');
			cursor=(cursor+(e.key==='ArrowDown'?1:-1)+found.length)%found.length;
			found[cursor].classList.add('is-active');
			found[cursor].scrollIntoView({block:'nearest'});
		});
		dialog.addEventListener('click',e=>{if(e.target===dialog)dialog.close();});
		function showMenu(open){
			root.classList.toggle('menu-open',open&&mobile.matches);
			section.inert=open&&mobile.matches;
			drawer.inert=!open&&mobile.matches;
			menuBtn.setAttribute('aria-expanded',String(mobile.matches?open:!collapsed));
			if(open)closeMenu.focus();else if(mobile.matches)menuBtn.focus({preventScroll:true});
		}
		function layout(){
			root.classList.toggle('is-small',collapsed&&!mobile.matches);
			showMenu(false);
		}
		function keypress(e){
			if(!host.isConnected) {document.removeEventListener('keydown',keypress);return;}
			if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'&&!root.querySelector('.pp-rebind-dialog[open]')){
				e.preventDefault();
				if(dialog.open)dialog.close();else command();
			}else if(e.key==='Escape'&&root.classList.contains('menu-open'))showMenu(false);
		}
		const modes={tailscale:'Tailscale',mihomo:'Mihomo',socks5:'SOCKS5',http:'HTTP',subscription:'订阅'};
		function sync(){
			const cfg=h.saved();
			const live=h.status();
			const enabled=cfg.enabled||live.state==='running'||live.protected;
			go.hidden=enabled || page!=='home';
			go.textContent=!cfg.macs.length?'选择设备':!cfg.node||dirty?'配置节点':'启用代理';
			go.disabled=h.busy()||h.readonly;
			tracker.run.hidden=!cfg.node;
			rightControls.hidden=!['home','logs'].includes(page);
			const rows=[
				['已选设备',cfg.macs.length+' 台'],
				['已暂停',cfg.macs.filter(m=>cfg.profiles?.[m]?.paused).length+' 台'],
				['出口策略',({single:'单节点',fallback:'故障切换','url-test':'自动择优'}[cfg.egress?.strategy]||'负载均衡')],
				['代理模式',cfg.routing?.mode==='rule'?'规则代理':'全局代理'],
				['代理来源',modes[cfg.mode]],
				['主节点',cfg.node?.name || cfg.node?.server || '未设置'],
				['入站设备',cfg.device],
				['断线保护',cfg.protect?'已开启':'未开启']
			];
			const signature=JSON.stringify([rows,page,dirty]);
			if(explain.dataset.version!==signature){
				explain.dataset.version=signature;
				const list=el('dl','pp-summary-list');
				for(const [name,value] of rows)list.append(el('div','',[el('dt','',name),el('dd','',value)]));
				explain.replaceChildren(el('h3','', '已保存的配置'),list,selectedMenu,logs);
			}
			next.hidden=page!=='devices';
			actions.hidden=!(dirty||['network','nodes','devices','profiles','routing','apps','outlets','groups'].includes(page));
			footer.classList.toggle('pp-inactive',actions.hidden);
			if(page==='devices'&&!next.parentNode)h.extra(next);
		}
		function visit(key,mac){
			page=key;
			const current=navItems.find(item=>item[0]===key);
			root.dataset.view=key;
			title.textContent=current[2];crumb.textContent=current[2];description.textContent=current[3];
			for(const [id,item] of Object.entries(navMap)){
				if(id===key)item.setAttribute('aria-current','page');
				else item.removeAttribute('aria-current');
			}
			tracker.logView.hidden=key!=='logs';
			tracker.overview.hidden=key!=='home';
			settings.hidden=key==='home'||key==='logs'||key==='traffic';
			h.traffic.section.hidden=key!=='traffic';
			if(key==='traffic')h.traffic.refresh();
			h.exits.groups.hidden=key!=='groups';
			h.tail.section.hidden=key!=='tailscale';
			if(key==='tailscale')h.tail.show();else h.tail.leave();
			left.hidden=key!=='devices';
			stack.hidden=!['network','nodes'].includes(key);
			h.profiles.section.hidden=key!=='profiles';
			h.policy.apps.hidden=key!=='apps';
			h.diagnose.section.hidden=key!=='diagnose';
			if(key==='profiles')h.profiles.choose(mac);
			if(key==='diagnose')h.diagnose.sync(mac);
			if(['routing','apps'].includes(key)&&mac!==undefined)h.policy.focus(mac);
			h.exits.section.hidden=key!=='outlets';
			h.policy.section.hidden=key!=='routing';
			right.hidden=key!=='nodes';
			advanced.hidden=key!=='network';
			if(key==='logs')tracker.show(mac);
			else tracker.leave();
			if(root.classList.contains('menu-open'))showMenu(false);
			error.hidden=true;
			section.scrollTop=0;sync();
		}
		const css=E('link',{rel:'stylesheet',href:L.resource('phoneproxy/style.css')+'?v=1.8.0'});
		root.append(drawer,curtain,section,dialog);
		tree.append(css,root);
		if('showPopover' in host)host.setAttribute('popover','manual');
		requestAnimationFrame(()=>{
			if(host.isConnected&&host.hasAttribute('popover')){
				try{host.showPopover();}catch{host.removeAttribute('popover');}
			}
		});
		css.addEventListener('error',()=>{host.removeAttribute('popover');root.replaceChildren(el('p','','管理样式加载失败，请强制刷新页面。'),exit);});
		layout();
		mobile.addEventListener('change',layout);
		document.addEventListener('keydown',keypress);
		window.addEventListener('pagehide',()=>{
			document.removeEventListener('keydown',keypress);
			mobile.removeEventListener('change',layout);
		},{once:true});
		return {
			host,visit,tree,
			sync(changed){dirty=changed;sync();}
		};
	}
});
