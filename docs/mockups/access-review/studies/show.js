// Isolated rehearsal for the three show-control studies. No device requests.
const root=document.querySelector('.page')
const area=root.dataset.page
const ui=relayUI
const heading=root.querySelector('h2')
const surface=ui.el('div','workspace')
const list=ui.el('div','queue')
const inspector=ui.el('div','inspector')
const overview=ui.el('div','overview')
const statusLine=ui.el('div','metrics')
const sections=[...root.querySelectorAll('section')]
const editor=get('scEdit')||get('autoForm')||get('schedForm')
const add=get('scAddPlace')||get('autoAdd')||get('schedAdd')
const search=ui.el('input',{type:'search',placeholder:area==='screens'?'Find a screen or place…':area==='automation'?'Find a rule or action…':'Find a schedule…'})
search.setAttribute('aria-label',search.placeholder)
let state,zone,planning,loaded=false
const commit=()=>parent.postMessage({showUpdate:state},'*')
const weekdays=['Sun','Mon','Tue','Wed','Thu','Fri','Sat']
const minutes=t=>Number(t.slice(0,2))*60+Number(t.slice(3))
const day=86400000
const dateString=date=>new Date(date).toISOString().slice(0,10)
function localNow(){
 const parts=new Intl.DateTimeFormat('en-US',{timeZone:zone.id,year:'numeric',month:'numeric',day:'numeric',hour:'numeric',minute:'numeric',hourCycle:'h23'}).formatToParts(Date.now())
 const values=Object.fromEntries(parts.map(x=>[x.type,Number(x.value)]))
 return Date.UTC(values.year,values.month-1,values.day,values.hour,values.minute)
}
const timeLabel=ms=>new Intl.DateTimeFormat('en-US',{timeZone:'UTC',weekday:'short',month:'short',day:'numeric',hour:'numeric',minute:'2-digit'}).format(ms)
// Wall-clock arithmetic keeps the same local start time across DST boundaries.
function timing(item){
 const now=localNow(),today=Math.floor(now/day)*day
 const spans=[]
 if(item.plan&&planning)spans.push([today+(600-item.before)*60000,today+(600+item.after)*60000])
 let expired=true
 for(const w of item.windows){
  const first=w.from?Date.parse(w.from):today-day
  const last=w.repeat==='once'?first:w.until?Date.parse(w.until):Infinity
  if(last>=today)expired=false
  const start=minutes(w.start),stop=minutes(w.stop)
  const base=Math.max(today-day,first)
  for(let date=base;date<=Math.min(last,base+day*14);date+=day){
   if(w.repeat==='weekly'&&!w.days.includes(new Date(date).getUTCDay()))continue
   spans.push([date+start*60000,date+stop*60000+(stop<start?day:0)])
  }
 }
 const merged=[]
 for(const span of spans.sort((a,b)=>a[0]-b[0])){
  const prev=merged.at(-1)
  if(prev&&prev[1]>=span[0])prev[1]=Math.max(prev[1],span[1])
  else merged.push(span)
 }
 const active=merged.find(([a,b])=>a<=now&&now<b)
 const next=merged.find(([a])=>a>now)
 return {active:!!active&&item.enabled,next:item.enabled?next?.[0]:null,label:!item.enabled?'Off':active?'Live until '+timeLabel(active[1]):next?timeLabel(next[0]):expired&&!item.plan?'Finished':'No upcoming window'}
}
function updateFloor(){
 const f=state.floor
 f.schedules=state.windows.map(x=>({name:x.name,ref:x.ref}))
 for(const screen of f.screens){
  const slot=state.windows.find(x=>x.ref===screen.schedule)
  const held=screen.hold.kind
  const scheduled=slot&&screen.during.kind&&timing(slot).active
  const choice=held?screen.hold:scheduled?screen.during:screen.normal
  screen.now={...choice,label:choice.kind,why:held?'Held until released':scheduled?slot.name:screen.kind==='panel'?'Caption panel':'Normal program'}
 }
 return f
}
function modifyFloor(path,p,method){
 const f=state.floor
 const [group,id,op]=path.split('/')
 const items=f[group],item=items.find(x=>x.id===Number(id))
 if(op==='flash'){
  const targets=group==='places'?f.screens.filter(x=>x.place_id===item.id):[item]
  const online=targets.filter(x=>x.online)
  for(const tile of document.querySelectorAll('.sc-tile')){
   if(online.some(s=>s.name===tile.querySelector('.sc-cap strong').textContent)){
    tile.classList.add('flashTest')
    setTimeout(()=>tile.classList.remove('flashTest'),1200)
   }
  }
  return {took:online.length}
 }
 if(op==='hold')item.hold=method==='DELETE'?{kind:'',ref:''}:p
 else if(method==='DELETE'){
  items.splice(items.indexOf(item),1)
  if(group==='places')for(const screen of f.screens)if(screen.place_id===item.id)screen.place_id=null
 }else if(method!=='GET'){
  if(p.name!==undefined){
   p.name=p.name.trim()
   if(!p.name||p.name.length>40)throw Error('Use a name between 1 and 40 characters.')
   const other=items.find(x=>x!==item&&x.name.toLowerCase()===p.name.toLowerCase())
   if(other){
    if(group==='places'||other.kind!=='browser')throw Error('That name is already in use.')
    item.links=[...new Set([...item.links,other.address,...other.links])]
    items.splice(items.indexOf(other),1)
   }
  }
  if(item)Object.assign(item,p)
  else items.push({id:state.next++,...p})
 }
 return updateFloor()
}
function ruleRequest(path,p,method){
 const a=state.automation
 for(const t of a.triggers)if(t.kind.startsWith('schedule.'))t.values=state.windows.map(x=>x.name)
 for(const option of a.actions){
  if(option.id==='screens.flash')option.choices=state.floor.screens.map(x=>x.name)
  if(option.id==='screens.flash_place')option.choices=state.floor.places.map(x=>x.name)
 }
 if(path.endsWith('rehearsal'))a.rehearsal=p.on
 else if(path.endsWith('preview')){
  const r=a.rules.find(x=>x.id===path.split('/')[2])
  const detail=r.actions.map(s=>a.actions.find(x=>x.id===s.action).label+(s.value?' · '+s.value:'')).join(' → ')
  a.log.unshift({at:Date.now()/1000,rule:r.name,trigger:r.trigger.kind,value:r.trigger.value,outcome:'preview',detail})
  a.log.length=Math.min(a.log.length,40)
  queueMicrotask(()=>get('autoLog').closest('section').querySelector('h3').textContent='Recent activity · Preview added')
  return {detail:'Would run '+detail}
 }else if(method==='PUT'){
  for(const rule of p.rules){
   if(!rule.name.trim()||!rule.actions.length)throw Error('Enter a rule name and add at least one action.')
   if(!rule.id)rule.id='rule-'+state.next++
  }
  a.rules=p.rules
 }
 return a
}
function simulate(path,p,method){
 const result=area==='screens'?modifyFloor(path,p,method):ruleRequest(path,p,method)
 if(method!=='GET')commit()
 return result
}
function applySearch(){
 const term=search.value.trim().toLowerCase()
 if(area==='screens'){
  for(const group of list.querySelectorAll('.sc-place')){
   const match=group.querySelector('h3').textContent.toLowerCase().includes(term)
   for(const tile of group.querySelectorAll('.sc-tile'))tile.hidden=!match&&!tile.textContent.toLowerCase().includes(term)
   group.hidden=!match&&!group.querySelector('.sc-tile:not([hidden])')
  }
 }else for(const row of list.querySelectorAll('tbody tr'))row.hidden=!row.textContent.toLowerCase().includes(term)
 const visible=list.querySelector('.sc-place:not([hidden]),tbody tr:not([hidden])')
 get('emptySearch').hidden=!term||!!visible
}
function metrics(){
 const f=state.floor,a=state.automation
 const counters=area==='screens'?[[f.screens.filter(x=>x.online).length+'/'+f.screens.length,'online'],[f.places.length,'places'],[f.screens.filter(x=>x.hold.kind).length,'held']]:
 area==='automation'?[[a.rules.filter(x=>x.enabled).length,'enabled'],[a.triggers.length,'triggers'],[a.actions.length,'actions']]:
 [[state.windows.filter(x=>x.enabled).length,'enabled'],[state.windows.filter(x=>x.enabled&&x.engine).length,'capture schedules'],[zone.label,'time zone']]
 statusLine.replaceChildren(...counters.map(([v,k])=>ui.el('span','',ui.el('strong','',String(v)),' '+k)))
}
function editorState(){
 overview.hidden=!editor.hidden
 if(variant===1)list.hidden=!editor.hidden
 if(!editor.hidden&&(variant!==0||innerWidth<900))editor.scrollIntoView({block:'start'})
}
function buildRoom(){
 root.querySelector('.sub').remove()
 const bar=ui.el('div','showBar',search,add)
 add.classList.add('primary')
 heading.append(statusLine)
 root.append(bar,surface)
 surface.append(list,inspector)
 inspector.append(editor,overview)
 list.append(ui.el('p',{id:'emptySearch',hidden:true},'No matches. Try another search.'))
 search.oninput=applySearch
 new MutationObserver(editorState).observe(editor,{attributes:true,attributeFilter:['hidden']})
 if(area==='screens'){
  list.append(get('scMain'))
  overview.append(ui.el('h3','','Room check'),ui.el('p','note','Flash a display to identify it. A hold stays in place until you choose Back to schedule.'))
  overview.append(ui.button('Schedules →',()=>parent.postMessage({page:'schedules'},'*')))
  const tabs=ui.el('div','tabs')
  let picked=''
  function places(){
   tabs.replaceChildren()
   for(const place of [{name:'All places'},...state.floor.places]){
    const b=ui.button(place.name,()=>{picked=place.name==='All places'?'':place.name;search.value=picked;applySearch();places()})
    b.setAttribute('aria-selected',String(picked===(place.id?place.name:'')))
    tabs.append(b)
   }
  }
  if(variant===1){
   list.prepend(tabs)
   search.addEventListener('input',()=>{picked='';places()})
  }
  let first=true
  new MutationObserver(()=>{
   places();applySearch();metrics()
   if(first&&variant===0&&innerWidth>=900){
    first=false
    list.querySelector('.sc-cap button')?.click()
   }
  }).observe(get('scMain'),{childList:true})
 }else if(area==='automation'){
  const [settings,rules,recent]=sections
  bar.before(settings)
  settings.classList.add('rehearsal')
  list.append(rules)
  rules.prepend(get('autoPreview'))
  overview.append(recent)
  get('autoName').required=true
  get('autoLive').parentElement.lastChild.textContent=' Allow this rule to run during rehearsal'
  const note=get('autoRehearsalNote')
  new MutationObserver(()=>{
   if(note.textContent==='Rules run for real.')note.textContent='Rules enabled. This study only simulates actions.'
  }).observe(note,{childList:true})
  new MutationObserver(()=>{applySearch();metrics()}).observe(get('autoList'),{childList:true})
  if(variant===1){
   const tabs=ui.el('div','tabs')
   const rulesBtn=ui.button('Rules',()=>toggle(false)),activity=ui.button('Recent activity',()=>toggle(true))
   function toggle(log){
    rules.hidden=log;recent.hidden=!log;search.hidden=log
    rulesBtn.setAttribute('aria-selected',String(!log));activity.setAttribute('aria-selected',String(log))
   }
   tabs.append(rulesBtn,activity);list.prepend(tabs);list.append(recent)
   toggle(false);add.addEventListener('click',()=>toggle(false))
  }
 }else setupSchedules()
 metrics();editorState()
}
window.addEventListener('message',event=>{
 if(event.source!==parent||loaded||!event.data?.showState)return
 loaded=true
 state=event.data.showState;zone=event.data.zone;planning=event.data.planning
 buildRoom()
 if(area==='schedules')return
 const script=document.createElement('script')
 script.src=area==='screens'?'../../../../app/static/screens.js':'../../../../app/static/automation.js'
 document.body.append(script)
})
parent.postMessage('showReady','*')
