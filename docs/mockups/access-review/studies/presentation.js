// Sample ProPresenter responses. All changes live only for the lifetime of this frame.
const lists=['Sunday service','Evening rehearsal'].map((name,i)=>({name,uuid:'list'+i}))
const programs=[
 ['Welcome','Welcome to Riverstone','We’re glad you’re here','Please take a seat'],
 ['Morning light','The hills grow bright','The valley wakes','A quiet hope in every heart','The morning light is here','Together we sing','The morning light is here'],
 ['Scripture reading','John 15','The vine and the branches','Love one another'],
 ['Message','Rooted in love','Stay connected','Grow together','Bear fruit'],
 ['Closing','Thank you for joining us','See you on Sunday']
]
const songs=programs.map(([name,...lines],j)=>({name,uuid:'song'+j,rev:1,cues:lines.map((text,index)=>({text,index,group:j===1?['Verse 1','Verse 1','Chorus','Chorus','Bridge','Chorus'][index]:'Slide',color:['#8bb6ff','#eeb17e','#54d5c7'][index%3]}))}))
const order=id=>id==='list1'?[1,4]:[0,1,2,3,4]
let list='list0',song=1,slide=0,serial=100
const setOf=(...names)=>names.map(name=>({name,uuid:'id'+serial++}))
const db={
 looks:setOf('Full screen','Lower third','Stream only').map((v,i)=>({...v,screens:[{slide:true,media:i===0},{slide:i!==2}]})),
 macros:setOf('Walk in','Start service','Close service'),timers:setOf('Service starts','Sermon').map((t,i)=>({...t,type:'countdown',seconds:i?1200:300})),
 messages:setOf('Parent paging','Welcome').map((m,i)=>({...m,text:i?'Welcome to Riverstone':'Please collect child {Number}',tokens:i?[]:[{name:'Number',kind:'text',text:'42'}]})),
 props:setOf('Church logo','Give online'),inputs:setOf('Camera 1','Camera 2','Slides return')
}
const stage={layouts:setOf('Lyrics + next','Timer','Notes'),screens:[{uuid:'stage',name:'Stage confidence',layout:''}]}
stage.screens[0].layout=stage.layouts[0].uuid
const settings={check:{macros:[],looks:[],timers:[],playlist:'Sunday service'},macros_mode:'all',macros_allowed:[]}
const state={configured:true,connected:true,view_only:false,look_id:db.looks[0].uuid,layers:{slide:true,media:true,audio:true},screens:{audience:true,stage:true,list:[{name:'Main room',type:'Audience',width:1920,height:1080},{name:'Confidence',type:'Stage'}]}}
const media={time:0,duration:240,playing:false,name:'Welcome loop'}
function take(s,i=0){song=s;slide=i;state.layers.slide=true}
function remaining(t){
 const seconds=t.type==='until'?t.seconds-(new Date().getHours()*3600+new Date().getMinutes()*60+new Date().getSeconds()):t.seconds
 const elapsed=(t.elapsed||0)+(t.start?(Date.now()-t.start)/1000:0)
 const v=t.type==='elapsed'?elapsed:(seconds||0)-elapsed
 return Math.floor(t.overrun?v:Math.max(0,v))
}
function snapshot(){
 const pres=songs[song],cur=pres.cues[slide],next=pres.cues[slide+1]
 Object.assign(state,{presentation:pres,slide_index:slide,current:state.layers.slide?cur:null,next,item:{title:pres.name,part:cur.group,playlist:lists.find(x=>x.uuid===list).name},
 playlist_active:{presentation:{playlist:{uuid:list},item:{index:order(list).indexOf(song)}}},
 timers:db.timers.map(t=>({id:t,time:(remaining(t)<0?'-':'')+new Date(Math.abs(remaining(t))*1000).toISOString().slice(11,19)}))})
 return {settings,state}
}
function clear(layer){
 state.layers[layer]=false
 if(db[layer])db[layer].forEach(x=>x.active=false)
}
function simulate(path,p,method,q){
 const [,kind,id,op,index]=path.split('/')
 const active=order(list)
 if(method==='GET'){
  if(!kind)return snapshot()
  if(kind==='live'){
   snapshot()
   const t=db.timers.find(t=>t.start)||db.timers[0]
   return {...state,live:state.layers.slide,title:state.presentation.name,part:state.current?.group,slide_number:slide+1,slide_count:state.presentation.cues.length,media:state.layers.media?media:null,timer:t&&{name:t.name,state:t.start?'running':'stopped',dir:t.type==='elapsed'?'up':'down',value:remaining(t)}}
  }
  if(kind==='slides')return songs.find(s=>s.uuid===q.get('uuid'))||songs[song]
  if(kind==='playlists'){
   if(!id)return {playlists:lists,active:snapshot().state.playlist_active}
   const ids=order(id)
   if(op==='items')return songs[ids[index]]
   return {count:ids.length,types:{presentation:ids.length},items:ids.map((n,i)=>({uuid:'item'+n,name:songs[n].name,index:i,presentation:songs[n].uuid,type:'presentation',status:'ok'}))}
  }
  if(kind==='objects')return {objects:db[id]}
  if(kind==='stage-layouts')return stage
  if(kind==='macros')return {mode:settings.macros_mode,macros:db.macros.map(m=>({...m,selected:settings.macros_allowed.includes(m.uuid)})).filter(m=>q.has('all')||settings.macros_mode==='all'||m.selected)}
  if(kind==='messages')return {messages:db.messages.map(m=>({...m,message:m.text,tokens:m.tokens||[]}))}
  if(kind==='check')return {rows:['playlist','looks','timers','macros'].map(k=>{
   const expected=[settings.check[k]].flat().filter(Boolean)
   const missing=expected.filter(n=>!(db[k]||lists).some(x=>x.name===n))
   return {id:k,label:k.toUpperCase(),status:missing.length?'fail':'pass',detail:missing.length?'Missing':expected.length?'All expected items found':'Available',items:missing.length?missing:expected}
  })}
  if(kind==='video-inputs')return {inputs:db.inputs}
  if(db[kind])return {[kind]:db[kind]}
  return
 }
 if(!kind){Object.assign(settings,p);return snapshot()}
 const target=db[kind]?.find(x=>x.uuid===id)
 const dir=p.direction==='next'?1:-1
 switch(kind){
 case 'step':take(song,(slide+dir+songs[song].cues.length)%songs[song].cues.length);break
 case 'slide':take(songs.findIndex(x=>x.uuid===p.uuid),p.index);break
 case 'item':take(active[(active.indexOf(song)+dir+active.length)%active.length]);break
 case 'playlists':list=id;take(order(id)[p.index]);break
 case 'screens':state.screens[p.kind]=p.on;break
 case 'stage-layouts':stage.screens[0].layout=op;break
 case 'clear':clear(p.layer);break
 case 'transport':media.time=p.seconds;media.duration=Math.max(240,p.seconds);state.layers.media=true;break
 case 'looks':state.look_id=id;break
 case 'timers':
  if(op==='start'&&!target.start)target.start=Date.now()
  if(op==='stop'&&target.start){target.elapsed=(target.elapsed||0)+(Date.now()-target.start)/1000;target.start=0}
  if(op==='reset'){target.start=0;target.elapsed=0}
  break
 case 'macros':take(active[target===db.macros[2]?active.length-1:0]);state.layers.audio=target!==db.macros[2];return {feedback:'Ran '+target.name}
 case 'video-inputs':state.layers.video_input=true;return {feedback:db.inputs.find(x=>x.uuid===id).name+' live'}
 case 'props':case 'messages':
  target.active=op==='trigger'
  if(p.tokens)target.tokens=p.tokens.map(x=>({...x,kind:'text'}))
  state.layers[kind]=db[kind].some(x=>x.active);break
 case 'objects':
  if(method==='DELETE')db[id]=db[id].filter(x=>x.uuid!==op)
  else if(op)Object.assign(db[id].find(x=>x.uuid===op),p)
  else db[id].push({...p,uuid:'new'+serial++,screens:id==='looks'?[{slide:true}]:undefined})
  break
 default:return
 }
 return {}
}
// Replace only Relay thumbnail URLs with locally drawn, cue-specific images.
const srcDescriptor=Object.getOwnPropertyDescriptor(HTMLImageElement.prototype,'src')
Object.defineProperty(HTMLImageElement.prototype,'src',{...srcDescriptor,set(url){
 const parts=url.split('?')[0].split('/')
 if(parts.includes('thumbnail')){
  const s=parts[4]==='playlists'?songs[order(parts[5])[Number(parts[7])]]:songs.find(x=>x.uuid===parts[5])
  const text=s?.cues[Number(parts.at(-1))]?.text||'Riverstone'
  url='data:image/svg+xml;charset=utf-8,'+encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 440 248"><rect width="440" height="248" fill="${s===songs[1]?'#965844':'#385971'}"/><circle cx="350" cy="64" r="30" fill="#ffcb98"/><path d="M0 85L130 170 230 85 330 148 440 110V248H0Z" fill="#422f43"/><path d="M0 148L160 217 440 126V248H0Z" fill="#172033"/><text x="220" y="132" text-anchor="middle" font-size="26" fill="white">${text}</text></svg>`)
 }
 srcDescriptor.set.call(this,url)
}})
