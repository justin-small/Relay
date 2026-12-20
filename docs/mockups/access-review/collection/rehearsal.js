// This adapter is loaded before the Relay controls. Never send a request to the venue.
(()=>{
 const root=document.documentElement
 const mode=new URLSearchParams(location.search).get('mode')==='2'?'grid':'console'
 root.dataset.study=mode
 const surface=location.pathname.split('/').pop().replace('.html','')
 root.dataset.surface=surface
 for(const key of ['localStorage','sessionStorage']){
  const store=new Map()
  Object.defineProperty(window,key,{value:{getItem:k=>store.get(k)??null,setItem:(k,v)=>store.set(k,String(v)),removeItem:k=>store.delete(k),clear:()=>store.clear()}})
 }
 let timer
 function notice(text){
  let out=document.getElementById('rehearsalNotice')
  if(!out){out=document.createElement('output');out.id='rehearsalNotice';document.body.append(out)}
  out.textContent=text
  out.hidden=false
  clearTimeout(timer)
  timer=setTimeout(()=>out.hidden=true,3000)
 }
 window.rehearsalNotice=notice
 let chat
 const charts=[
  {id:'a',title:'Opening instrumental',key:'D',chart:'INTRO   | D   | G   | Bm  | A   |\nVERSE   | D   | A   | Bm  | G   |\nBRIDGE  | Em  | G   | A   | A   |'},
  {id:'b',title:'Closing instrumental',key:'C',chart:'INTRO   | C   | F   | G   | C   |\nOUTRO   | Am  | F   | G   | C   |'}
 ]
 const buttons=['Stage manager','Front of house','Lighting'].map((name,i)=>({id:i+1,name,icon:'bell',state:'off'}))
 const cameras=['Wide','Stage left','Lectern'].map((name,i)=>({n:i+1,name,program:i===0,preview:i===1}))
 window.EventSource=class extends EventTarget{
  constructor(url){
   super()
   this.readyState=1
   const path=new URL(url,'https://relay.invalid')
   queueMicrotask(()=>{
    this.onopen?.()
    const send=data=>this.onmessage?.({data:JSON.stringify(data)})
    const stream=path.searchParams.get('stream')
    if(path.pathname==='/api/admin/status/stream')return send({type:'panels',panels:[],boards:[
     {board:'crowpanel-7',label:'CrowPanel Advance 7″',online:0,outdated:0},
     {board:'guition-jc8012p4a1c',label:'Guition JC8012P4A1C 10.1″',online:0,outdated:0}
    ]})
    if(path.pathname==='/crew/api/chat/stream'){chat=send;send({type:'ready'});return}
    if(path.pathname==='/talkback/member/stream'){
     const text=path.searchParams.get('lane')==='stage'?'Stand by for the opening cue.':'Lectern mic is ready.'
     send({type:'state',listening:true})
     send({type:'line',text,id:1,marks:[]})
     return
    }
    if(stream==='alert')return send({type:'alerts',buttons})
    if(stream==='tally'||stream==='status'){
     const pulse=()=>{
      if(!this.readyState||this.readyState===2)return
      if(stream==='tally')send({active:true,cameras})
      else send({type:'status',server_time:Date.now()/1000,on_air:true,streams:[{label:'Sunday service',on_air:true,health:'ok',viewers:86}],running:true,languages:['Spanish'],input:{state:'ok',dbfs:-19},viewers:24})
     }
     pulse()
     this.timer=setInterval(pulse,4000)
     return
    }
    if(path.pathname==='/stream'&&['translation','transcription'].includes(stream)){
     const key=path.searchParams.get('stream')==='transcription'?'ENGLISH':path.searchParams.get('lang')?.toUpperCase()
     const lines=(sampleLines[key]||sampleLines.SPANISH).slice(0,surface==='screen'||surface==='present'?2:3).map(text=>({text}))
     this.onmessage?.({data:JSON.stringify({type:'snapshot',lines})})
    }
   })
  }
  close(){clearInterval(this.timer);this.readyState=2}
 }
 // Only these configuration forms have local save behavior. Never store access secrets.
 const settings=new Set(['obs','reaper','reaper/projects','dmx','wireless-mics','open-sound-meter',
  'prodmesh-rta','ups','tally-arbiter','discovery','parent-paging','intercom/production','intercom/health',
  'audio_mixers','song-key','levels','audiobus','mixreport','metering','propresenter','button-surface',
  'rf-monitor','youtube','youtube/schedule','alert-events'])
 function updateKnown(target,fields){
  if(!target||typeof target!=='object')return
  for(const field of Object.keys(target)){
   if(!Object.hasOwn(fields,field)||/password|secret|token|community|passphrase|api_key/i.test(field))continue
   if(target[field]&&typeof target[field]==='object'&&!Array.isArray(target[field]))updateKnown(target[field],fields[field]||{})
   else target[field]=fields[field]
  }
 }
 window.fetch=async(input,options={})=>{
  const path=new URL(input.url||input,'https://relay.invalid').pathname
  const method=options.method||input.method||'GET'
  const data=window.rehearsalData||{}
  const now=Date.now()/1000
  const params=new URL(input.url||input,'https://relay.invalid').searchParams
  const payload=typeof options.body==='string'&&options.body.startsWith('{')?JSON.parse(options.body):{}
  if(path==='/api/crew/planning-center/chart'){
   const item=charts.find(c=>c.id===params.get('item'))||charts[0]
   return Response.json({plan:'Sunday service',types:[],items:charts,live:'a',item:{...item,type:'song',files:[],arrangement:'Service band'}})
  }
  if(path==='/crew/api/chat/send'){
   const messages=data['/crew/api/chat/history'].messages
   const message={id:(messages.at(-1)?.id||0)+1,channel:'team',user_id:1,author:'Owner',body:payload.body,ts:now}
   messages.push(message)
   return Response.json({message})
  }
  if(method==='DELETE'&&path.startsWith('/crew/api/chat/message/')){
   const id=Number(path.split('/').pop())
   const history=data['/crew/api/chat/history']
   history.messages=history.messages.filter(m=>m.id!==id)
   chat?.({type:'delete',channel:'team',id})
   return Response.json({ok:true})
  }
  if(path==='/crew/api/chat/push'){
   const info=data['/crew/api/chat/channels']
   info.channels[0].push=Boolean(payload.on)
   return Response.json(info)
  }
  if(path.startsWith('/api/admin/stage-timer')){
   const view=data['/api/admin/stage-timer']
   view.server_time=now
   const remaining=view.kind==='up'?now-view.at:view.at-now
   switch(path.split('/').pop()){
    case 'set':
     view.label=payload.label
     view.kind=payload.kind||'down'
     view.running=!!payload.until
     view.total=view.held=payload.until?Math.round(payload.until-now):payload.seconds||0
     view.at=payload.until||null
     break
    case 'start':
     if(!view.running)view.at=now+(view.kind==='up'?-view.held:view.held)
     view.running=true
     break
    case 'pause':if(view.running)view.held=Math.round(remaining);view.running=false;break
    case 'reset':view.running=false;view.held=view.total;break
    case 'add':if(view.running)view.at+=payload.seconds*(view.kind==='up'?-1:1);else view.held+=payload.seconds;break
    case 'times':view.warn=payload.warn_s;view.alert=payload.alert_s;break
    case 'message':view.message={text:payload.text,until:payload.seconds?now+payload.seconds:null};break
    case 'clear':view.message=null;break
    case 'follow':view.follow=payload.on;break
   }
   return Response.json(view)
  }
  // A long poll must not immediately replay the same revision.
  if(path==='/api/admin/audio_mixers/wait'&&params.get('since')===String(data[path].version))
   await new Promise(resolve=>setTimeout(resolve,15000))
  if(method==='GET'&&Object.hasOwn(data,path))return Response.json(data[path])
  if(surface==='alert'&&path.endsWith('/send')){
   const row=buttons.find(b=>path==='/api/alerts/'+b.id+'/send')
   if(row){
    row.state=row.state==='on'?'off':'on'
    row.from=JSON.parse(options.body).from
    return Response.json({buttons})
   }
  }
  if(method==='PUT'||method==='POST'){
   const key=path.replace(/^\/api\/admin\//,'').replace(/\/(settings|thresholds)$/,'')
   if(settings.has(key)&&path.startsWith('/api/admin/')){
    const record=data['/api/admin/'+key]
    updateKnown(record,payload)
    updateKnown(record.settings,payload)
    updateKnown(record.config,payload)
    if(key==='youtube/schedule')updateKnown(record.schedule,payload)
    if(key==='audio_mixers')data['/api/admin/audio_mixers/wait']=record
    notice('Settings applied in this preview only')
    return Response.json(record)
   }
   if(path==='/api/admin/config'&&(payload.ai||payload.realtime||payload.audio_lane)){
    const state=data['/api/admin/state']
    updateKnown(state.config,payload)
    notice('Settings applied in this preview only')
    return Response.json(state)
   }
  }
  if(method!=='GET'){
   notice('Preview only · No changes sent to Relay')
  }else console.debug('Missing rehearsal data',path)
  return Response.json({error:'Requires a connected Relay server.'},{status:503})
 }
 document.addEventListener('keydown',e=>{
  if((e.metaKey||e.ctrlKey)&&e.key==='k'){e.preventDefault();e.stopImmediatePropagation();parent.postMessage('directory','*')}
  if(!e.metaKey&&!e.ctrlKey&&!e.altKey&&!e.target.closest('input,textarea,select,[contenteditable]')&&/^[12]$/.test(e.key))parent.postMessage(Number(e.key),'*')
 },true)
 const destinations={'/':'_chooser','/admin':'health','/home':'_home','/crew':'_crew','/login':'_login','/logout':'_login','/alert':'_alert','/transcription':'_transcription','/translation':'_translation','/both':'_both','/screen':'_screen','/overlay':'_overlay','/present':'_present','/tally':'_tally','/status':'_status'}
 document.addEventListener('click',event=>{
  const a=event.target.closest('a[href]')
  if(!a||a.hasAttribute('download'))return
  const href=a.getAttribute('href')
  const dest=new URL(href,'https://relay.invalid')
  const id=dest.hash.slice(1)
  if(href.startsWith('#')&&!document.getElementById('page-'+id))return
  event.preventDefault()
  const page=href.startsWith('#')||dest.pathname==='/admin'&&id?id:destinations[dest.pathname]
  if(page)parent.postMessage({page},'*')
  else notice('External links are disabled in this rehearsal.')
 },true)
 document.addEventListener('submit',event=>{
  event.preventDefault()
  if(surface==='login')parent.postMessage({page:'_home'},'*')
 })
 window.open=()=>{notice('External windows are disabled in this rehearsal.');return null}
})()
