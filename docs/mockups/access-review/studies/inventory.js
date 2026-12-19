const now=()=>Date.now()/1000
const devices=[]
function device(name,kind,model,parent,uplink_port,count=0){
 const i=devices.length+1
 const d={id:'d'+i,mac:'02:00:00:00:00:'+i.toString(16).padStart(2,'0'),name,own_name:name,kind,model,parent:parent?.id,uplink_port,ips:['192.0.2.'+i],seen_by:['unifi'],stale_by:[],tags:[model],ports:Array.from({length:count},(_,k)=>({port:k+1,up:false,name:'Port '+(k+1),warn:'',errors:0}))}
 if(parent){
  const p=parent.ports[uplink_port-1]
  Object.assign(p,{up:true,client:name,client_mac:d.mac,speed:1000,poe_w:kind==='ap'?11:0,bps:28000000})
 }
 devices.push(d)
 return d
}
const gateway=device('Main gateway','gateway','UDM-Pro',null,null,11)
const booth=device('Booth switch','switch','USW-Pro-24-PoE',gateway,11,26)
booth.poe_w=39;booth.poe_budget_w=400
Object.assign(booth.ports[25],{up:true,uplink:true,client:gateway.name,speed:10000})
gateway.ports[10].speed=10000
const ap=device('Lobby Wi-Fi','ap','U6-Pro',booth,12)
const endpoints=['Relay server','Audio desk','Stage box','ProPresenter','Camera 1','Camera 2','Camera 3','Lobby display','Stage timer','Lighting desk','Streaming PC'].map((name,i)=>{
 const d=device(name,i?'av':'relay',['Workstation','Console','Stage box','Mac Studio','PTZ','PTZ','PTZ','Display','Panel','DMX','OBS'][i],booth,i+1)
 d.ndi=[3,4,5,6,10].includes(i);d.dante=i===1||i===2
 if(i>=4&&i<=6)booth.ports[i].poe_w=[8,10,10][i-4]
 return d
})
Object.assign(booth.ports[5],{speed:100,warn:'Expected 1 Gbps',errors:4})
const ports=['Booth LAN','Media LAN'].map((name,i)=>({id:'en'+i,key:'en'+i,name:'en'+i,friendly_name:name,ipv4:['192.0.2.'+(4+i*30)],up:true,present:true,known:true,default_route:!i,speed_mbps:1000,kind:'Ethernet',mac:'02:00:00:00:01:0'+i}))
const netState={ports,warnings:[],notices:[],classes:['Operator panel','Viewers','Discovery','NDI','Dante','Talkback'].map((label,i)=>({id:'class'+i,label,owner:'Relay',port_id:i>=3?'en1':'en0',policy:'strict',status:'ok',address:ports[i>=3?1:0].ipv4[0]}))}
const mapData={devices,relay_ports:ports,has_switch_source:true,notes:{d9:'Balcony · check patch cable'},names:{},places:[{name:'Control booth',gear:['d1','d2']},{name:'Lobby',gear:['d3']}],issues:[{level:'warn',switch:'d2',port:6,device:'d9',title:'Camera 2 · Slow link',detail:'Booth switch, port 6 · 100 Mbps instead of 1 Gbps'}],sources:['UniFi','NDI','Dante'].map((label,i)=>({id:label.toLowerCase(),label,on:true,at:now(),count:[14,5,2][i],adds:['Network equipment and clients','Video sources','Audio endpoints'][i]}))}
const gear=[booth,...endpoints].map(d=>({ref:d.id,name:d.name,kind:d.kind,ports:(d.ports.length?d.ports:[{port:1}]).map(p=>({ref:d.id+':'+p.port,key:String(p.port),shown:'Port '+p.port,kind:'ethernet',gear:d.name,gear_ref:d.id,device:d.name,port:'Port '+p.port,where:'Booth'}))}))
let cableId=1
const connector=ref=>gear.flatMap(d=>d.ports).find(x=>x.ref===ref)
const cables=endpoints.map((d,i)=>({id:cableId++,a:gear[0].ports[i],b:gear[i+1].ports[0],note:d.name}))
function documents(){
 return {cables,patch:gear.map(d=>({device:d.name,rack:'Booth',ports:d.ports.map(p=>({port:p.shown,note:p.note||'',to:cables.filter(c=>[c.a.ref,c.b.ref].includes(p.ref)).map(c=>({...c.a.ref===p.ref?c.b:c.a,cable:c.id}))}))}))}
}
function channel(id,name,provider){
 return {id,ref:'channel'+id,shown:name,name,providers:[provider],kind:'video',ends:[{id,provider,gear_name:'Camera 2',key:name}],note:'',feeds:[],fed_by:[],asked:[]}
}
const channels=[channel(1,'Balcony','NDI'),channel(2,'Camera 2','OBS'),channel(3,'Front','NDI')]
const suggestions=[{a:channels[0],b:channels[1],why:'name'}]
const alerts={settings:{kinds:['port'],devices:[],after_s:60,button:'Network'},kinds:['port','poe','offline','source','note'],buttons:['Network','Booth'],open:[]}
const snapshots={snapshots:[],ignore:[],clients:false}
const checks={routes:['NDI','Dante'].map(label=>({label,kind:label.toLowerCase(),state:'unset',rows:[],presets:[{id:1,name:'Sunday service'},{id:2,name:'Rehearsal'}]})),modules:['NDI','Dante','ProPresenter','UniFi'].map(name=>({name,health:'ok'}))}
const speed={at:now()-360,down_mbps:852,up_mbps:605,ping_ms:9,latency_ms:9}
const internet={status:'ok',availability:99.99,latency_ms:9,drops:0,monitors:[{target:'Gateway'}],probe:{gateway:{ms:1,loss:0},outside:{ms:9,loss:0}},speedtest:speed,down_bps:46000000,up_bps:18000000}
const consoleData={
 settings:{host:'192.0.2.1',port:443,site:'default',poll_s:30,away_s:300,probe_target:'192.0.2.1',api_key_set:true,fingerprint:'Simulated certificate'},
 configured:true,level:'ok',api:'v2',checked_at:now(),site:{name:'Riverstone'},stream:{state:'ok',events:2},part_problems:{},warnings:[],internet,speedtests:[speed],
 gear:[gateway,booth,ap].map(g=>({...g,online:true,poe_w:g.poe_w??null,version:'Demo',ip:g.ips[0],warnings:[]})),
 clients:endpoints.map(d=>({...d,ip:d.ips[0],wired:true,where:'Booth · '+d.uplink_port,since:now()-500})),
 wifi:{radios:['2.4 GHz','5 GHz'].map((band,i)=>({band,ap:ap.name,channel:i?36:6,clients:i?15:6,busy_pct:16,retries_pct:3,neighbours:2})),weak:[]},
 av:{devices:endpoints.filter(d=>d.ndi||d.dante).map(d=>({...d,kinds:[d.ndi?'ndi':'dante'],bps:d.ndi?72000000:1200000,peers:['Relay server']}))},
 events:[{ts:now()-180,name:'Camera 2',mac:endpoints[5].mac,kind:'join',where:'Booth switch'}],changes:[{at:now()-600,who:'Booth',text:'Updated port profile',properties:[]}],signins:1
}
function simulate(path,p,method,q){
 const [root,part,id,op]=path.split('/')
 if(root==='unifi'){
  if(part==='history')return {rows:Array.from({length:48},(_,i)=>({ts:now()-(47-i)*Number(q.get('hours'))*75,down_bps:2e7+1e7*Math.cos(i*.7),up_bps:7e6+5e6*Math.sin(i),latency_ms:8+i%7,ext_ms:6+i%4,ext_loss:0,gw_loss:0})),peaks:{...internet,ext_loss:0}}
  if(part==='settings'){
   const {api_key,password,...safe}=p
   Object.assign(consoleData.settings,safe)
   if(p.clear_user)consoleData.settings.username=''
  }
  if(part==='trust'){
   consoleData.untrusted=method==='DELETE'?'Simulated certificate':''
   consoleData.settings.fingerprint=consoleData.untrusted?'':'Simulated certificate'
  }
  if(part==='refresh')consoleData.checked_at=now()
  return consoleData
 }
 if(root==='routes')return {routes:[],salvos:[]}
 if(root!=='network')return
 switch(part){
 case undefined:
 case 'classes':
  if(op==='test')return {ok:true,detail:'Rehearsal · Interface available'}
  if(id)Object.assign(netState.classes.find(x=>x.id===id),p,{address:ports.find(x=>x.id===p.port_id)?.ipv4[0]||'Default'})
  ports.forEach(x=>x.classes=netState.classes.filter(t=>t.port_id===x.id).map(t=>t.id))
  return netState
 case 'ports':
  if(id==='relay')ports.find(x=>x.id===op).relay_name=p.name
  return netState
 case 'map':
  if(p.places)mapData.places=p.places
  if(p.names){Object.assign(mapData.names,p.names);devices.forEach(d=>d.name=mapData.names[d.id]||d.own_name)}
  if(p.notes)Object.assign(mapData.notes,p.notes)
  return {...mapData,cables,generated_at:now()}
 case 'cables':
  if(op==='note')cables.find(c=>c.id===Number(id)).note=p.text
  else if(method==='DELETE')cables.splice(cables.findIndex(c=>c.id===Number(id)),1)
  else if(method==='POST'){
   const a=connector(p.a),b=connector(p.b)
   if(!a||!b||a===b)return
   cables.push({id:cableId++,a,b,note:p.note})
  }
  return {cables,gear}
 case 'trace':{
  const points=gear.flatMap(g=>g.ports.map(p=>({name:p.shown,device:g.name,id:p.ref})))
  const side=(a,b)=>({links:cables.filter(c=>c[a].ref===q.get('from')).map(c=>({by:'Cable '+c.id,node:{name:c[b].shown,device:c[b].gear,note:c.note,links:[]}}))})
  return {points,upstream:side('b','a'),downstream:side('a','b')}
 }
 case 'channels':{
  const c=channels.find(c=>c.id===Number(id))
  if(op==='rename')c.name=c.shown=p.name
  if(op==='note')c.note=p.text
  if(method==='DELETE')channels.splice(channels.indexOf(c),1)
  if(id==='merge'){channels[0].ends.push(...channels[1].ends);channels.splice(1,1)}
  if(id==='split'){
   const group=channels.find(c=>c.ends.some(e=>e.id===p.end))
   const end=group.ends.splice(group.ends.findIndex(e=>e.id===p.end),1)[0]
   channels.push(channel(end.id,end.key,end.provider))
  }
  if(id==='merge'||id==='decline'||method==='DELETE')suggestions.length=0
  return {channels,suggestions}
 }
 case 'docs':return documents()
 case 'alerts':
  if(p.kinds)alerts.settings=p
  alerts.open=alerts.settings.kinds.includes('port')?mapData.issues:[]
  return alerts
 case 'snapshots':{
  const ss=snapshots.snapshots,s=ss.find(x=>x.id===Number(id))
  if(op==='compare'){
   const keys=()=>cables.map(c=>c.id)
   const names=c=>({a:c.a.gear,b:c.b.gear})
   return {name:s.name,added:[],missing:[],unknown:[],moved:[],speeds:[],cables_added:cables.filter(c=>!s.cables.some(old=>old.id===c.id)).map(names),cables_removed:s.cables.filter(c=>!keys().includes(c.id)).map(names),settings:s.routes===JSON.stringify(netState.classes)?[]:['Interface assignments changed']}
  }
  if(id==='ignore')Object.assign(snapshots,{ignore:p.devices,clients:p.clients})
  else if(method==='DELETE')ss.splice(ss.indexOf(s),1)
  else if(method==='POST')ss.push({id:Date.now(),at:new Date().toISOString(),name:p.name||'Rehearsal',cables:structuredClone(cables),routes:JSON.stringify(netState.classes)})
  return snapshots
 }
 case 'checks':
  if(p.kind)Object.assign(checks.routes.find(r=>r.kind===p.kind),p,{state:p.preset===1?'ok':p.preset?'differs':'unset',rows:p.preset===2?[{name:'Booth',expected:'Stage',actual:'Main'}]:[]})
  return checks
 }
}
