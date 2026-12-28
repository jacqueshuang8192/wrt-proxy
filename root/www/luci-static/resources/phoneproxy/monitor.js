'use strict';
'require baseclass';
'require rpc';

const declare = method => rpc.declare({object:'phoneproxy',method,params:[]});
const readActivity = declare('activity');
const testExit = rpc.declare({object:'phoneproxy',method:'probe',params:['token','index']});
const clearActivity = declare('clear');
const bytes = n => {
	n = Number(n) || 0;
	const i = Math.min(4,Math.floor(Math.log(Math.max(n,1))/Math.log(1024)));
	return (n/Math.pow(1024,i)).toLocaleString('zh-CN',{maximumFractionDigits:i ? 1 : 0}) + ' ' + ['B','KiB','MiB','GiB','TiB'][i];
};
function clock(t) {
	return new Date(t*1000).toLocaleTimeString('zh-CN',{hour12:false,hour:'2-digit',minute:'2-digit',second:'2-digit'});
}
function verdict(e) {
	return e.state==='idle'?'idle':e.state==='rejected'?'rejected':e.state === 'received' ? 'ok' : e.state === 'pending' ? 'pending' : 'problem';
}
const verdictText = {idle:'空连接',received:'已回传',pending:'连接中',waiting:'等待超时',failed:'连接失败',empty:'无回传',rejected:'规则拒绝'};
const routeText = {proxy:'代理',direct:'直连',reject:'拒绝',unknown:'待确认'};

return baseclass.extend({
	create(helpers,initial,inventory,readonly) {
		const {el,button,icon,select,styleControl,notice} = helpers;
		let cfg=initial.config, status=initial.status, clients=inventory.devices || [];
		let rows=[], available=true, when=0, paused=false, sequence=0, probing=false;
		let probingResult=null, testingRevision=null, clearConfirm=false;
		const label = mac => {
			const d=clients.find(d=>d.mac===mac);
			return cfg.profiles?.[mac]?.alias || d?.name || d?.ip || mac;
		};
		const inScope = row => cfg.macs.includes(row.mac)&&!cfg.profiles?.[row.mac]?.paused;
		const cards=el('div','pp-cards');
		const numbers={},details={};
		for(const [id,text,glyph] of [['devices','代理设备','devices'],['ok','已回传','circleCheck'],['problem','异常连接','alert'],['down','下行数据','download']]) {
			numbers[id]=el('strong','pp-metric','—');
			details[id]=el('div','pp-card-hint');
			cards.append(el('article','pp-card pp-statistic',[
				el('div','pp-stat-top',[el('span','',text),icon(glyph)]),numbers[id],details[id]
			]));
		}
		const caption=el('p','pp-muted');
		const range=select('range',[['15','最近 15 分钟'],['5','最近 5 分钟'],['1','最近 1 分钟']],'15');
		range.setAttribute('aria-label','趋势时间范围');
		const chart=el('div','pp-chart');
		const graphic=el('section','pp-card pp-chart-card',[
			el('div','pp-section-head',[el('h3','','连接趋势'),range]),
			caption,chart
		]);
		styleControl(range,null);
		const peers=el('div','pp-peers');
		const nodeName=button('','pp-link pp-dashboard-node',()=>helpers.visit('routing'));
		const community=el('section','pp-card pp-peers-card',[
			el('div','pp-section-head',[el('h3','','设备动态'),button('管理设备','pp-link',()=>helpers.visit('devices'))]),
			nodeName,peers
		]);
		const recentList=el('div','pp-log-list');
		const recentPanel=el('div','pp-card pp-latest',[
			el('div','pp-section-head',[el('h3','','最近连接'),button(['全部日志',icon('arrow')],'pp-link',()=>helpers.visit('logs'))])
		]);
		const emptyState=el('div','pp-start');
		const overview=el('div','pp-dashboard',[emptyState,cards,el('div','pp-dashboard-grid',[graphic,community]),recentPanel]);
		overview.setAttribute('aria-label','运行概览');
		let boardKey='';
		range.onchange=()=>render();
		function graph(){
			const windows=Number(range.value);
			const n=windows===15?15:windows===5?15:12;
			const step=windows*60/n;
			const stopAt=Math.ceil((when+1)/step)*step,from=stopAt-n*step;
			const data=Array.from({length:n},()=>({ok:0,pending:0,problem:0}));
			for(const entry of rows){
				const idx=Math.floor((entry.time-from)/step);
				if(data[idx]&&Object.hasOwn(data[idx],verdict(entry)))data[idx][verdict(entry)]++;
			}
			const high=Math.max(1,...data.map(d=>d.ok+d.pending+d.problem));
			const max=high<4?4:Math.ceil(high/4)*4;
			const y=el('div','pp-y',Array.from({length:5},(_,i)=>el('span','',String(max-i*max/4))));
			const plot=el('div','pp-plot');
			for(const [i,bar] of data.entries()){
				const time=clock(from+i*step);
				const group=el('div','pp-graph-column');
				const summary=time+'  已回传 '+bar.ok+'，连接中 '+bar.pending+'，未回传 '+bar.problem;
				group.title=summary;
				group.setAttribute('aria-label',summary);
				for(const id of ['problem','pending','ok']){
					const dataBar=el('span','pp-segment pp-seg-'+id);
					dataBar.style.height=(100*bar[id]/max)+'%';
					group.append(dataBar);
				}
				if(i%3===0)group.append(el('span','pp-x',windows===15?time.slice(0,5):time.slice(3)));
				plot.append(group);
			}
			const labels=el('div','pp-graph-key');
			for(const [key,text] of [['ok','已回传'],['pending','连接中'],['problem','异常连接']]){
				labels.append(el('span','',[el('i','pp-seg-'+key),text]));
			}
			chart.replaceChildren(el('div','pp-graph-area',[y,plot]),labels);
			if(!data.some(d=>d.ok+d.pending+d.problem)){
				chart.append(el('div','pp-no-samples',status.state==='running'?'等待设备建立新连接':'启用代理后显示趋势'));
			}
		}
		function deviceActivity(){
			const node=status.group?.current || (cfg.mode==='http'||cfg.mode==='socks5'?cfg.node?.server:cfg.node?.name);
			nodeName.textContent=(cfg.routing?.mode==='rule'?'规则代理':'全局代理')+' · '+(node||'尚未选择节点')+' · '+cfg.device;
			nodeName.title=nodeName.textContent+' · 查看分流规则';
			peers.replaceChildren();
			for(const mac of cfg.macs){
				const device=clients.find(d=>d.mac===mac);
				const last=rows.find(r=>r.mac===mac);
				const amount=rows.filter(r=>r.mac===mac).reduce((sum,r)=>sum+r.download,0);
				const glyph=el('span','pp-avatar',icon(device?.wifi?'phone':'devices'));
				const history=last && when-last.last<120;
				const outcome=cfg.profiles?.[mac]?.paused?'已暂停':status.state!=='running'?'已停用':history?(routeText[last.route]||'待确认')+' · '+verdictText[last.state]:
					last?'近期无连接':device?.wifi?'已关联':device?.reachable?'近期可达':device?'未确认在线':'离线保留';
				const row=button([
					glyph,el('span','pp-peer-desc',[el('strong','',label(mac)),el('span','pp-muted',device?.ip||mac)]),
					el('span','pp-peer-end',[el('strong','',bytes(amount)),el('span','pp-peer-state',outcome)])
				],'pp-peer',()=>helpers.visit('logs',mac));
				row.dataset.state=history?verdict(last):'idle';
				row.title=mac+' · 查看此设备的日志';
				peers.append(row);
			}
			if(!cfg.macs.length)peers.append(el('div','pp-zero-peers',[icon('devices'),el('span','','尚未选择需要代理的设备'),button('选择设备','pp-secondary',()=>helpers.visit('devices'))]));
		}
		const result=el('section','pp-test-result');
		result.hidden=true;
		let subject='';
		const run=button([icon('pulse'),'检测出口'],'pp-run-probe',()=>check());
		async function check(candidate=null) {
			if(probing || readonly || (!candidate&&!cfg.node))return;
			subject=candidate ? candidate.name : (cfg.mode==='socks5'||cfg.mode==='http'?cfg.node.server:cfg.node.name);
			probing=true;
			testingRevision=cfg.revision;
			probingResult=null;
			renderTest();
			try {
				if (candidate) result.scrollIntoView({block:'center'});
				const response=await testExit(candidate?.token||'',candidate?.index??0);
				if(testingRevision===cfg.revision) probingResult=response;
			} catch { probingResult={error:'未能完成检测，请检查服务和管理连接。'}; }
			finally { probing=false;renderTest(); }
		}
		run.title='通过主节点与直连分别测试，实际出口请看连接日志';
		function renderTest() {
			run.disabled=readonly || probing || !status.core || !cfg.node;
			run.setAttribute('aria-busy',String(probing));
			run.replaceChildren(icon(probing?'loader':'pulse'),probing?'检测中…':'检测出口');
			const r=probingResult;
			result.hidden=(!probing&&!r) || testingRevision!==cfg.revision;
			if(result.hidden)return;
			const heading=probing?'正在对比直连和代理出口…':(
				{different:'代理已响应，出口 IP 不同',same:'代理已响应，出口 IP 相同',received:'代理 HTTPS 测试通过',failed:'节点检测失败'}[r.outcome] || '检测未完成'
			);
			const extra=[];
			if(!probing) {
				if(r.reason || r.error) extra.push(r.reason || r.error);
				if (r.direct) extra.push('直连 '+r.direct);
				if (r.proxy) extra.push('代理 '+r.proxy);
				if (!r.direct && r.proxy) extra.push('直连未返回地址');
				if(r.ms!=null) extra.push(Number(r.ms).toLocaleString('zh-CN')+' ms');
				if(r.time) extra.push(clock(r.time));
			}
			const close=button('收起','pp-link',()=>{probingResult=null;renderTest();});
			close.hidden=probing;
			result.dataset.kind=probing?'pending':r?.error || r?.outcome==='failed'?'bad':r?.outcome==='same'?'same':'ok';
			result.replaceChildren(el('div','',[el('strong','',heading+' · '+subject),
				el('p','',extra.length ? extra.join(' · ') : '请求 Cloudflare，必要时使用 Google 的 204 检测地址。'),
				el('p','pp-muted','这是主节点的独立测试。设备实际使用的节点请看「连接日志」。')]),close);
		}

		const logView=el('section','pp-activity');
		const deviceFilter=select('events-device',[['all','全部设备']],'all');
		const stateFilter=select('events-state',[['all','全部状态'],['ok','已回传'],['problem','异常连接'],['pending','连接中'],['idle','空连接'],['rejected','规则拒绝']],'all');
		const protocol=select('events-protocol',[['all','全部协议'],['TCP','TCP'],['UDP','UDP']],'all');
		const routeFilter=select('events-route',[['all','全部出口'],...Object.entries(routeText)],'all');
		for(const [s,name] of [[deviceFilter,'日志设备'],[routeFilter,'分流出口'],[stateFilter,'日志状态'],[protocol,'日志协议']]){
			s.setAttribute('aria-label',name);
			s.addEventListener('change',()=>{clearConfirm=false;drawTable();});
		}
		const filters=el('div','pp-log-filters',[deviceFilter,routeFilter,stateFilter,protocol]);
		styleControl(routeFilter,null);
		styleControl(deviceFilter,'wifi');
		styleControl(stateFilter,null);
		styleControl(protocol,null);
		const pause=button('暂停刷新','pp-secondary',()=>{
			paused=!paused;
			pause.textContent=paused?'继续刷新':'暂停刷新';
			pause.setAttribute('aria-pressed',String(paused));
			if(!paused)refresh();
			drawTable();
		});
		const clear=button('清空日志','pp-link',async()=>{
			if(readonly)return;
			if(!clearConfirm) {
				clearConfirm=true;
				clear.textContent='确认清空';
				setTimeout(()=>{clearConfirm=false;clear.textContent='清空日志';},4000);
				return;
			}
			clearConfirm=false;
			clear.disabled=true;
			try {
				sequence++;
				const response=await clearActivity();
				if(!response.ok) throw new Error(response.error);
				rows=[]; when=response.time;
				render();
			}catch(e){notice(e.message || '清空日志失败',true);}
			finally{clear.disabled=readonly;clear.textContent='清空日志';}
		});
		clear.disabled=readonly;
		const heading=el('div','pp-log-heading',[el('h3','','最近记录'),el('div','pp-row',[pause,clear])]);
		const meta=el('div','pp-log-meta');
		const results=el('div','pp-log-list');
		const machine=el('div','pp-rule-counts');
		const tableHeader=el('div','pp-log-row pp-log-head',['时间','设备','目标地址 / 命中规则','协议','发送','回传','结果'].map(t=>el('span','',t)));
		recentPanel.append(tableHeader.cloneNode(true),recentList);
		const note=el('p','pp-log-note','最近 15 分钟最多保留 120 条内存记录。未发送数据即关闭的空连接、规则拒绝单独记录，不计入异常。出口和命中规则来自 Mihomo，MATCH 表示默认出口。已回传表示收到了下行数据，不代表网页或登录成功。UDP 为定时采样，拦截和普通 DNS 另计。');
		logView.append(heading,filters,machine,meta,tableHeader,results,note);
		let lastList='';
		function drawTable() {
			const mac=deviceFilter.value;
			const counts=(mac==='all'?status.counts:status.perDevice?.[mac]) || {};
			machine.replaceChildren(...[['tcp','TCP 命中'],['udp','UDP 转发'],['block','UDP 拦截'],['dns','DNS 接管']].map(([key,text])=>
				el('span','',[text+' ',el('strong','',Number(counts[key]||0).toLocaleString('zh-CN'))])));
			const shown=rows.filter(e=>(mac==='all'||mac===e.mac) &&
				(routeFilter.value==='all'||e.route===routeFilter.value) &&
				(stateFilter.value==='all'||verdict(e)===stateFilter.value) &&
				(protocol.value==='all'||protocol.value===e.protocol));
			meta.textContent='共 '+shown.length+' 条 · '+(paused?'已暂停':when?'更新于 '+clock(when):'等待新连接');
			tableHeader.hidden=shown.length===0;
			clear.disabled=readonly||!rows.length;
			const key=JSON.stringify([shown,available,mac,routeFilter.value,protocol.value,stateFilter.value,status.state,clients.map(d=>[d.mac,d.name,d.ip])]);
			if(key===lastList)return;
			lastList=key;
			const fragment=document.createDocumentFragment();
			for(const e of shown)fragment.append(entryLine(e));
			if(!shown.length) {
				const hasFilter=routeFilter.value!=='all'||deviceFilter.value!=='all'||stateFilter.value!=='all'||protocol.value!=='all';
				const text=status.state!=='running'?'代理停用期间不记录新连接。':
					!available?'日志服务暂时不可用，请检查手机代理进程。':
					hasFilter?'当前筛选条件下没有记录。':'请在已选手机上打开一个新网页，这里会显示该连接的结果。';
				const empty=el('div','pp-log-empty',[icon('pulse'),el('p','',text)]);
				if(hasFilter)empty.append(button('清除筛选','pp-link',()=>{routeFilter.value=protocol.value=stateFilter.value=deviceFilter.value='all';drawTable();}));
				fragment.append(empty);
			}
			results.replaceChildren(fragment);
		}
		let filterSignature='';
		function syncFilter(){
			const signature=cfg.macs.map(mac=>mac+label(mac)).join('|');
			if(filterSignature===signature) return;
			filterSignature=signature;
			const requested=deviceFilter.value;
			deviceFilter.replaceChildren(new Option('全部设备','all'));
			cfg.macs.forEach(m=>deviceFilter.append(new Option(label(m)+' · '+m.slice(-5),m)));
			deviceFilter.value=cfg.macs.includes(requested)?requested:'all';
		}
		function entryLine(e) {
			const name=label(e.mac);
			const route=el('span','pp-log-route',routeText[e.route]||'待确认');
			route.dataset.route=e.route||'unknown';
			const address=el('span','pp-log-destination',[el('span','',e.target||'未取得目标'),
				el('span','pp-detail',[route,e.rule?' · '+e.rule:''])]);
			const detail=el('span','pp-log-who',[el('strong','',name),el('span','',name===e.source?e.mac:e.source)]);
			detail.title=e.mac;
			if(e.route==='proxy'&&e.node)address.append(el('span','pp-detail pp-used-node',e.group?e.group+' → '+e.node:e.node));
			const state=el('span','pp-outcome-text pp-'+verdict(e),verdictText[e.state]||'待确认');
			const verdictCell=el('span','pp-log-verdict',[state]);
			if(verdict(e)!=='ok')verdictCell.append(el('span','pp-detail',e.detail));
			const line=el('div','pp-log-row',[
				el('span','pp-time',clock(e.time)),detail,address,el('span','pp-transport',e.protocol),
				el('span','pp-transfer pp-up',bytes(e.upload)),el('span','pp-transfer pp-down',bytes(e.download)),verdictCell
			]);
			line.title=e.detail;
			return line;
		}
		function render(){
			const active=status.state==='running';
			const labels=rows.reduce((a,row)=>{a[verdict(row)]++;a.download+=row.download;return a;},{ok:0,pending:0,problem:0,idle:0,rejected:0,download:0});
			const online=clients.filter(c=>inScope(c)&&(c.wifi||c.reachable)).length;
			const latest=rows.find(r=>r.state==='received');
			const recentRows=rows.filter(r=>when-r.last<120);
			const key=JSON.stringify([cfg.revision,status.state,status.group?.current,status.protected,available,Math.floor(when/5),range.value,rows,clients.map(c=>[c.mac,c.ip,c.name,c.wifi,c.reachable])]);
			if(boardKey!==key){
				boardKey=key;
				numbers.devices.textContent=String(cfg.macs.filter(mac=>!cfg.profiles?.[mac]?.paused).length);
				details.devices.textContent=active?online+' 台近期在线':'代理未启用';
				numbers.ok.textContent=String(labels.ok);
				const from=kind=>rows.filter(row=>row.state==='received'&&row.route===kind).length;
				details.ok.textContent=latest?'代理 '+from('proxy')+' · 直连 '+from('direct'):'暂无实际下行数据';
				numbers.problem.textContent=String(labels.problem);
				details.problem.textContent=labels.idle+' 空连接 · '+labels.rejected+' 已拒绝';
				numbers.down.textContent=bytes(labels.download);
				details.down.textContent='最近 '+rows.length+' 条连接';
				caption.textContent='按发起时间统计，不含空连接和规则拒绝，最多保留 120 条。';
				const issue=recentRows.filter(r=>r.route==='proxy'&&verdict(r)==='problem').length;
				const proxyOK=recentRows.some(r=>r.route==='proxy'&&r.state==='received');
				const text=!active?(status.protected?'服务异常，断线保护正阻止设备直连。':
					cfg.node?'服务已停用。可以先检测保存的节点，再启用代理。':'先选择设备，再添加节点或拉取订阅。')
					:!available?'暂时无法读取设备日志，请检查服务状态。'
					:issue && !proxyOK?'近两分钟有 '+issue+' 条代理连接未回传。请检测出口或更换节点。'
					:!recentRows.length?(online?'近两分钟没有设备连接。请在已选手机上打开一个新网页。':'尚未确认设备在线。重连后自动沿用代理，MAC 变化请到设备管理重新绑定。')
					:'';
				emptyState.hidden=!text;
				emptyState.dataset.bad=String(active&&!!issue&&!proxyOK||!available||!!status.error);
				emptyState.replaceChildren(icon('info'),el('span','',text));
				graph();deviceActivity();
				recentList.replaceChildren(...rows.slice(0,5).map(entryLine));
				if(!rows.length)recentList.append(el('p','pp-no-log',active?'暂时没有连接记录。':'启用代理后，设备连接将显示在这里。'));
			}
			syncFilter();
			if(!logView.hidden)drawTable();
			helpers.onChange(rows,when);
		}
		async function refresh(){
			if((paused&&!logView.hidden)||status.state!=='running')return;
			const id=++sequence;
			try{
				const a=await readActivity();
				if(id!==sequence || (paused&&!logView.hidden))return;
				available=!!a.ok;when=a.time||0;
				helpers.onHits(a.hits||[]);
				rows=(a.entries||[]).filter(inScope).sort((a,b)=>b.last-a.last || b.id-a.id);
			}catch { if(id!==sequence)return;available=false;rows=[]; }
			render();
		}
		return {
			overview,result,run,logView,refresh,check,
			leave(){
				if(paused){paused=false;pause.textContent='暂停刷新';pause.setAttribute('aria-pressed','false');}
			},
			show(mac){
				if(paused){paused=false;pause.textContent='暂停刷新';pause.setAttribute('aria-pressed','false');}
				syncFilter();
				if(mac) {deviceFilter.value=mac;routeFilter.value=protocol.value=stateFilter.value='all';}
				drawTable();
				refresh();
			},
			update(next,s,inv){
				clients=inv.devices||[];
				if(cfg.revision!==next.revision || s.state!=='running') {
					helpers.onHits([]);
					sequence++;rows=[];available=true;when=0;lastList='';
					if(cfg.revision!==next.revision)probingResult=null;
				}
				cfg=next;status=s;
				render();renderTest();
			}
		};
	}
});
