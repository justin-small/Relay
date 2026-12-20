let editing=null
function connected(item){
 return state.floor.screens.filter(x=>x.schedule===item.ref).map(x=>x.name)
}
function scheduleRow(item){
 const uses=connected(item),status=timing(item)
 const title=ui.el('div','schedname',item.name)
 const info=ui.el('td','',title)
 for(const w of item.windows){
  const when=w.repeat==='once'?w.from:w.days.map(d=>weekdays[d]).join(' · ')
  info.append(ui.el('div','note',when+'　'+w.start+' – '+w.stop+(w.stop<w.start?' +1 day':'')))
 }
 if(item.plan)info.append(ui.el('div','note','Plan times · −'+item.before+' / +'+item.after+' min'))
 info.append(ui.el('div','usage',[item.engine?'Capture':'',...uses].filter(Boolean).join(' · ')||'No linked outputs'))
 const toggle=ui.el('input',{type:'checkbox',checked:item.enabled})
 toggle.setAttribute('aria-label','Enable '+item.name)
 toggle.onchange=async()=>{item.enabled=toggle.checked;await commit();drawSchedules()}
 const remove=ui.button('Delete',async()=>{
  if(uses.length){feedback('Change the schedule on '+uses.join(', ')+' first.');return}
  if(!await ui.confirm('Delete “'+item.name+'”?'))return
  state.windows=state.windows.filter(x=>x!==item)
  if(item===editing)closeSchedule()
  await commit();drawSchedules()
 },'danger')
 const actions=ui.el('div','ctl',ui.button('Edit',()=>openSchedule(item)),remove)
 return ui.el('tr',item===editing?'selected':'',info,
  ui.el('td','next',ui.el('small','',status.active?'Active now':'Next start'),status.label),
  ui.el('td','',ui.el('label','switch',toggle,ui.el('span','slider'))),ui.el('td','',actions))
}
function drawSchedules(){
 const rows=state.windows.map(scheduleRow)
 get('schedList').replaceChildren(...rows)
 if(!rows.length)get('schedList').append(ui.el('tr','',ui.el('td',{colSpan:4},'No schedules yet. Add a schedule to get started.')))
 const slots=state.windows.filter(x=>x.enabled&&x.engine).map(x=>({...timing(x),name:x.name}))
 const next=slots.filter(x=>x.next).sort((a,b)=>a.next-b.next)[0]
 const active=slots.filter(x=>x.active)
 get('schedStatus').textContent=(active.length?'Active now · '+active.map(x=>x.name).join(', ')+'　':'')+(next?'Next capture · '+timeLabel(next.next)+' · '+next.name:'No upcoming capture')+' · '+zone.label
 paintWeek();metrics();applySearch()
}
function appendWindow(data={repeat:'weekly',days:[0],start:'09:00',stop:'10:30'}){
 const input=(type,value)=>ui.el('input',{type,value:value||''})
 const type=ui.el('select')
 type.add(new Option('Every week','weekly'));type.add(new Option('One date','once'))
 type.value=data.repeat
 const from=input('date',data.from),until=input('date',data.until)
 const days=ui.el('div','dayGroup')
 weekdays.forEach((day,i)=>days.append(ui.el('label','',ui.el('input',{type:'checkbox',checked:data.days.includes(i)}),day)))
 const start=input('time',data.start),stop=input('time',data.stop)
 start.required=stop.required=true
 const overnight=ui.el('small','usage')
 const label=(text,control)=>ui.el('label','field',text,control)
 const a=label('Starting on',from),b=label('Ending on',until)
 const row=ui.el('div','windowCard',label('Repeats',type),days,ui.el('div','pair',a,b),ui.el('div','pair',label('Start time',start),label('Stop time',stop)),overnight,ui.button('Remove this window',()=>row.remove(),'sm danger'))
 function sync(){
  const once=type.value==='once'
  a.firstChild.textContent=once?'Date':'Starting on'
  b.hidden=days.hidden=from.required=once
  until.disabled=once
  overnight.textContent=stop.value<start.value?'Ends the following day':''
 }
 type.onchange=start.oninput=stop.oninput=sync
 sync()
 row.read=()=>{
  const weekly=type.value==='weekly'
  const selected=[...days.querySelectorAll('input')].flatMap((x,i)=>x.checked?[i]:[])
  if(weekly&&!selected.length)throw Error('Select at least one day for each weekly window.')
  if(stop.value===start.value)throw Error('Start and stop must be different.')
  if(weekly&&until.value&&from.value>until.value)throw Error('The end date must follow the start date.')
  return {repeat:type.value,days:weekly?selected:[],start:start.value,stop:stop.value,from:from.value,until:weekly?until.value:''}
 }
 get('schedWindows').append(row)
}
function openSchedule(item){
 editing=item
 const draft=item||{windows:[undefined],name:'',before:30,after:120,engine:false,plan:false}
 get('schedFormTitle').textContent=item?'Edit schedule':'New schedule'
 get('schedName').value=draft.name
 get('schedWindows').replaceChildren()
 draft.windows.forEach(appendWindow)
 get('schedPlan').checked=draft.plan
 get('schedPlanTimes').hidden=!draft.plan
 get('schedPlanBefore').value=draft.before
 get('schedPlanAfter').value=draft.after
 get('schedEngine').checked=draft.engine
 const used=item?connected(item):[]
 get('schedUsedBox').hidden=!used.length
 get('schedUsed').replaceChildren(...used.map(x=>ui.el('li','',x)))
 editor.hidden=false
 drawSchedules()
 if(innerWidth<900||variant!==0)get('schedName').focus()
}
function closeSchedule(){
 editor.hidden=true;editing=null;drawSchedules()
}
function setupSchedules(){
 const [schedules,help]=sections
 if(variant===1){
  const tabs=ui.el('div','tabs')
  for(const name of ['All','Capture','Displays','Off']){
   const choose=ui.button(name,()=>{
    scope=name
    for(const button of tabs.children)button.setAttribute('aria-selected',String(button===choose))
    applySearch()
   })
   choose.setAttribute('aria-selected',String(name===scope))
   tabs.append(choose)
  }
  list.append(tabs)
 }
 list.append(schedules)
 schedules.querySelector('h3').remove()
 const note=schedules.querySelector('p')
 note.textContent='Schedules can drive capture, displays, board rotations and crew calls. Change Relay’s time zone in Appearance.'
 const guide=ui.el('details','',ui.el('summary','','How schedules work'),note,help.querySelector('.note'))
 help.remove()
 list.append(guide)
 get('schedStatus').removeAttribute('style')
 root.querySelector('.showBar').before(get('schedStatus'))
 addWeek()
 const cue=get('schedCue')
 get('schedCueBox').hidden=false
 for(const option of ['Nothing','Service intro','House lights down'])cue.add(new Option(option,option==='Nothing'?'':option))
 cue.value=state.cue
 cue.onchange=async()=>{state.cue=cue.value;await commit();feedback('Early start cue saved in rehearsal')}
 get('schedPlanOff').hidden=planning
 get('schedPlan').onchange=()=>{get('schedPlanTimes').hidden=!get('schedPlan').checked}
 get('schedPlanBox').append(ui.el('small','note','Sample service today · 10:00 AM '+zone.label))
 get('schedAddWindow').onclick=()=>appendWindow()
 add.onclick=()=>openSchedule(null)
 get('schedCancel').onclick=closeSchedule
 get('schedName').required=true
 editor.onsubmit=async e=>{
  e.preventDefault()
  const name=get('schedName').value.trim()
  if(!name||state.windows.some(x=>x!==editing&&x.name.toLowerCase()===name.toLowerCase()))return feedback('Choose a unique schedule name.')
  let windows
  try{windows=[...get('schedWindows').children].map(x=>x.read())}
  catch(error){feedback(error.message);return}
  const plan=get('schedPlan').checked
  if(!plan&&!windows.length)return feedback('Add a window or use service times.')
  const result={name,windows,plan,before:Number(get('schedPlanBefore').value),after:Number(get('schedPlanAfter').value),engine:get('schedEngine').checked}
  if(editing)Object.assign(editing,result)
  else state.windows.push({...result,ref:'window-'+state.next++,enabled:true})
  search.value='';dayFilter=null;scope='All';for(const b of list.querySelectorAll('.tabs button'))b.setAttribute('aria-selected',String(b.textContent==='All'));await commit();closeSchedule();feedback('Schedule saved in rehearsal')
 }
 overview.append(ui.el('h3','','Linked displays'),ui.el('p','note','Choose when a display switches programs in its screen settings.'),ui.button('Screens →',()=>parent.postMessage({page:'screens'},'*')))
 if(variant===0&&innerWidth>=900&&state.windows.length)openSchedule(state.windows[0])
 else drawSchedules()
}

// Seven local calendar days. A window crossing midnight occupies both days.
let dayFilter=null
const week=relayUI.el('div','weekStrip')
week.setAttribute('role','group')
week.setAttribute('aria-label','Filter by scheduled day')
function occupies(item,date){
 return item.enabled&&timing(item).spans.some(([start,end])=>start<date+day&&end>date)
}
function paintWeek(){
 const start=Math.floor(localNow()/day)*day
 const nodes=[]
 for(let i=0;i<7;i++){
  const date=start+i*day
  const label=new Date(date).toLocaleDateString('en-US',{timeZone:'UTC',weekday:'long',month:'short',day:'numeric'})
  const active=state.windows.filter(item=>occupies(item,date))
  const button=ui.button('',()=>{
   dayFilter=dayFilter===date?null:date
   for(const b of week.children)b.setAttribute('aria-pressed',String(Number(b.dataset.date)===dayFilter))
   applySearch()
  })
  button.dataset.date=String(date)
  button.setAttribute('aria-pressed',String(dayFilter===date))
  button.title=label+' · '+(active.map(x=>x.name).join(', ')||'No active schedules')
  button.setAttribute('aria-label',button.title)
  const strip=ui.el('span','hours')
  for(const item of active){
   for(const [a,b] of timing(item).spans){
    const left=Math.max(0,(a-date)/day)
    const right=Math.min(1,(b-date)/day)
    if(right<=left)continue
    const band=ui.el('span',item.engine?'capture':'display')
    band.style.left=left*100+'%'
    band.style.width=(right-left)*100+'%'
    strip.append(band)
   }
  }
  button.append(ui.el('span','',i===0?'Today':weekdays[new Date(date).getUTCDay()]),ui.el('strong','',String(new Date(date).getUTCDate())),strip)
  nodes.push(button)
 }
 week.replaceChildren(...nodes)
}
function addWeek(){
 const legend=ui.el('div','weekLegend',ui.el('span','', 'Next 7 days'),ui.el('span','capture','Capture'),ui.el('span','display','Other schedules'))
 const clear=ui.button('Clear day',()=>{
  dayFilter=null
  for(const b of week.children)b.setAttribute('aria-pressed','false')
  applySearch()
 })
 clear.id='clearDay'
 legend.append(clear)
 get('schedStatus').after(legend,week)
}
