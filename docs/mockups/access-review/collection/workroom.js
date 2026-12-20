// Keep Relay's forms, field IDs and event handlers intact across both layouts.
(()=>{
 const root=document.documentElement
 const surface=root.dataset.surface
 const grid=root.dataset.study==='grid'
 function node(tag,cls,text){
  const n=document.createElement(tag)
  n.className=cls
  if(text)n.textContent=text
  return n
 }
 function shortcut(label,page){
  const b=node('button','shortcut',label)
  b.type='button'
  b.addEventListener('click',()=>parent.postMessage({page},'*'))
  return b
 }
 // For each workspace, keep the next task, setup and diagnostic destinations nearby.
 const routes={
  audio:['Patch inputs','audiobus','Session health','health'],
  audiobus:['Caption input','audio','Trace a signal','signalmap'],
  panels:['Manage screens','screens','Alert routing','alerts'],
  alerts:['Set up panels','panels','Try alert sender','_alert'],
  boards:['Assign a display','screens','Schedule content','schedules'],
  credentials:['Choose AI models','aimodels','Security settings','security'],
  aimodels:['Provider keys','credentials','Target languages','targets'],
  racks:['Network devices','network','Cable routing','signalmap'],
  blackmagic:['Camera inventory','cameras','Camera tally','_tally'],
  buttonsurface:['Automation rules','automation','Lighting cues','lighting'],
  dmx:['Lighting cues','lighting','Network interfaces','connections'],
  lighting:['DMX network','dmx','Panel buttons','buttonsurface'],
  commandcenter:['Choose AI models','aimodels','Review changes','audit'],
  ndi:['Network devices','network','Video sources','cameras'],
  obs:['Caption output','overlay','Stream status','_status'],
  planningcenter:['Crew assignments','crew','Service schedules','schedules'],
  ppsongs:['Control slides','ppcontrol','Slide displays','pplive'],
  pplive:['Display screens','screens','Control slides','ppcontrol'],
  propresenter:['Control slides','ppcontrol','Slide displays','pplive'],
  reaper:['Connect a helper','helpers','Recording rules','automation'],
  stagetimer:['Stage displays','screens','Show schedules','schedules'],
  youtube:['OBS Studio','obs','Stream status','_status'],
  alertevents:['Route alerts','alerts','Talkback lanes','talkback'],
  crew:['Service plans','planningcenter','Open crew app','_crew'],
  intercom:['Signed-in phones','intercom-phones','Remote crew','intercom-remote'],
  'intercom-phones':['Crew enrollment','crew','Intercom channels','intercom'],
  'intercom-remote':['Intercom health','intercom','Audio bus','audiobus'],
  parentpaging:['ProPresenter setup','propresenter','Room screens','screens'],
  tallyarbiter:['Camera inventory','cameras','Tally preview','_tally'],
  cameras:['Scan for devices','discovery','Tally Arbiter','tallyarbiter'],
  signage:['Manage screens','screens','Create a board','boards'],
  audio_mixers:['Patch audio','audiobus','Wireless mics','wirelessmics'],
  dante:['Network devices','network','Signal map','signalmap'],
  opensoundmeter:['Audio input','audio','Network interfaces','connections'],
  prodmeshrta:['Audio bus','audiobus','Network interfaces','connections'],
  rf_monitor:['Wireless mics','wirelessmics','Alert routing','alerts'],
  signalmap:['Audio bus','audiobus','Network devices','network'],
  songkey:['Song library','ppsongs','ProPresenter setup','propresenter'],
  talkback:['Audio lanes','audiobus','Crew talkback','_crew-talkback'],
  wirelessmics:['Find receivers','discovery','RF monitor','rf_monitor'],
  remoteaccess:['Viewer links','urls','Access policy','security'],
  discovery:['Network interfaces','connections','Network devices','network'],
  ups:['Find a UPS','discovery','Route alerts','alerts'],
  helpers:['Audio bus','audiobus','Connections','connections'],
  connections:['Network devices','network','Discover devices','discovery'],
  security:['User access','users','Audit log','audit'],
  account:['My home','_home','Sign out','_login']
 }
 function tabbedSections(page,id,index,sections){
  const buttons=node('div','sectionTabs')
  buttons.setAttribute('role','tablist')
  buttons.setAttribute('aria-label','Tasks')
  if(grid){
   const first=id==='propresenter'?page.querySelector('.ppsettings'):page.querySelector(':scope > section,:scope > .ytcards,:scope > #amDesks,:scope > .flashcta,:scope > .abar')
   first.before(buttons)
  }else index.append(buttons)
  const shared={
   panels:['.flashcta',0],
   audiobus:['#abSave',1],
   aimodels:['#aiCatalogue',1],
   wirelessmics:[':scope > .ctl',1,2,3],
   alertevents:[':scope > .ctl',0,1,2]
  }[id]
  let extra=shared&&page.querySelector(shared[0])
  if(id==='audiobus')extra=extra.parentElement
  return studyTabs.attach({page,id,buttons,sections,grid,groups:studyGroups[id],extra,extraTabs:shared?.slice(1)})
 }
 function innerTasks(page){
  const groups=[
   ['ndi-in','[data-ndipane="in"]',['Sources','Service monitoring','Panel video']],
   ['ndi-out','[data-ndipane="out"]',['TV routing','Page outputs','Test patterns']],
   ['ndi-setup','[data-ndipane="setup"]',['Discovery','NDI Bridge','Browser preview']],
   ['signage-live','[data-sgpane="takeover"]',['Active takeovers','Push a file','Live view','Alerts']],
   ['signage-setup','[data-sgpane="settings"]',['Schedule','Screen alerts','Screen port']]
  ]
  for(const [key,selector,labels] of groups){
   const pane=page.querySelector(selector)
   if(pane)studyTabs.inner(pane,key,[...pane.querySelectorAll(':scope>section')],labels)
  }
  const wiring=page.querySelector('#bmPaneWiring .bmdrawer')
  if(wiring){
   // Keep the inspector visible when a cable is selected.
   const parts=[...wiring.querySelectorAll(':scope>section')].slice(1)
   studyTabs.inner(wiring,'wiring',parts,['On air','Cable suggestions'])
  }
 }
 function operator(){
  const id=location.hash.slice(1)
  const page=document.getElementById('page-'+id)
  if(!page||!Object.hasOwn(routes,id))return
  const route=routes[id]
  const deck=node('div','desk')
  const nav=node('nav','taskRail')
  nav.setAttribute('aria-label','Workspace shortcuts')
  page.before(deck)
  deck.append(nav,page)
  const title=page.querySelector(':scope > .title')||node('h2','title','Boards')
  const intro=page.querySelector(':scope > .sub')
  const header=node('div','workHead')
  const introBox=node('div','introBox')
  introBox.append(title)
  if(intro){
   if(intro.textContent.length>155){
    const explanation=node('details','helpText')
    explanation.append(node('summary','','How this works'),intro)
    introBox.append(explanation)
   }else introBox.append(intro)
  }
  header.append(introBox)
  deck.before(header)
  const index=node('div','workIndex')
  const related=node('div','related')
  related.append(node('strong','workLabel','Related screens'),shortcut(route[0],route[1]),shortcut(route[2],route[3]))
  nav.append(index,related)
  const tabs=page.querySelector(':scope > .tabs:not(.pagetabs)')
  if(tabs)tabs.classList.add('taskTabs')
  // Long system navigation stays one click away on a phone.
  const groupTabs=page.querySelector(':scope > .pagetabs')
  if(groupTabs&&innerWidth<740){
   const group=node('details','pageGroup')
   group.append(node('summary','',id.startsWith('pp')||id==='propresenter'?'ProPresenter pages':'System pages'))
   groupTabs.before(group)
   group.append(groupTabs)
  }
  const sections=[...page.querySelectorAll(id==='propresenter'?'.ppsbody>section':
   ':scope>section,:scope>details:not(.pageGroup),:scope>.ytcards,:scope>#amDesks')]
  const selectTask=Object.hasOwn(studyGroups,id)?tabbedSections(page,id,index,sections):null
  innerTasks(page)
  if(selectTask)deck.classList.add('hasTasks')
  if(grid&&!selectTask&&sections.length===2)page.classList.add('mosaic')
  if(!grid&&tabs){
   page.classList.add('tabDesk')
  }
  // Find actions inside long forms without cloning or replacing the original controls.
  const search=node('input','taskLookup')
  search.type='search'
  search.placeholder=selectTask?'Search all tabs…':'Find a control…'
  search.setAttribute('aria-label','Find a control on this screen')
  const results=node('div','controlMatches')
  results.setAttribute('aria-live','polite')
  const find=node('div','findBox')
  find.append(search,results)
  header.append(find)
  const jump=target=>{
   selectTask?.(target)
   if(target.matches('.sectionChoice'))target.click()
   target.dispatchEvent(new Event('study-reveal',{bubbles:true}))
   for(let n=target;n&&n!==page;n=n.parentElement)if(n.tagName==='DETAILS')n.open=true
   target.scrollIntoView({block:'start'})
   if(!target.matches('button,summary,input,select,textarea,a'))target.tabIndex=-1
   target.focus({preventScroll:true})
  }
  function makeIndex(){
   index.replaceChildren()
   const parts=sections.filter(s=>!s.hidden&&s.querySelector('h3,h4,summary,legend'))
   if(parts.length<2)return
   index.append(node('strong','workLabel','On this page'))
   for(const section of parts){
    const h=section.querySelector('h3,h4,summary,legend')
    const button=node('button','jumpSection',(h.firstChild?.textContent.trim()||h.textContent).trim().slice(0,54))
    button.type='button'
    button.onclick=()=>jump(section)
    index.append(button)
   }
  }
  if(!selectTask)makeIndex()
  search.oninput=()=>{
   results.replaceChildren()
   const term=search.value.trim().toLowerCase()
   if(!term)return
   const tabs=deck.querySelectorAll('.sectionChoice')
   const controls=page.querySelectorAll('button:not(.sectionChoice),label,summary,h3,h4,input[aria-label],select[aria-label]')
   for(const el of [...tabs,...controls]){
    if(el.closest('[hidden],.ppsnav,.ppjobs'))continue
    const label=(el.getAttribute('aria-label')||el.innerText||el.textContent).trim().replace(/\s+/g,' ')
    if(!label.toLowerCase().includes(term))continue
    const b=node('button','jumpSection',label.slice(0,70))
    b.onclick=()=>{results.replaceChildren();search.value='';jump(el.control||el)}
    results.append(b)
    if(results.childElementCount>=7)break
   }
   if(!results.childElementCount)results.append(node('p','note','No matching controls.'))
  }
  search.onkeydown=e=>{
   if(e.key==='Enter')results.querySelector('button')?.click()
   if(e.key==='Escape'){search.value='';results.replaceChildren()}
  }
  window.addEventListener('hashchange',()=>{
   const next=location.hash.slice(1)
   if(next!==id&&document.getElementById('page-'+next))parent.postMessage({page:next},'*')
  })
  const refresh=()=>{
   for(const el of page.querySelectorAll('*')){
    if(!el.clientHeight||el.matches('textarea,input,select,dialog,dialog *'))continue
    const style=getComputedStyle(el)
    if(style.position==='sticky')el.classList.add('unpin')
    if(['scroll','auto'].includes(style.overflowY)&&el.scrollHeight>el.clientHeight+2)el.classList.add('flowing')
   }
  }
  let pending
  const request=()=>{cancelAnimationFrame(pending);pending=requestAnimationFrame(refresh)}
  new MutationObserver(request).observe(page,{childList:true,subtree:true,attributes:true,attributeFilter:['hidden']})
  window.addEventListener('resize',request)
  request()
 }
 function phone(){
  const tabs=document.querySelector('.cr-tabs')
  const title=document.querySelector('.cr-bar h1')
  const select=node('select','crewPicker')
  select.setAttribute('aria-label','Crew tools')
  for(const tab of tabs.querySelectorAll('button')){
   if(tab.dataset.tab==='intercom')tab.querySelector('span').textContent='Intercom'
   tab.hidden=false
   select.add(new Option(tab.innerText.trim()||tab.textContent.trim(),tab.dataset.tab))
  }
  title.after(select)
  const current=()=>{
   const shown=document.querySelector('.cr-panel:not([hidden])')
   const id=shown?shown.id.slice(6):location.hash.slice(1)||'home'
   const tab=document.getElementById('tab-'+id)
   if(!tab)return
   select.value=id
   title.textContent=id==='home'?'Crew home':tab.textContent.trim()
   const panel=document.getElementById('panel-'+id)
   for(const item of panel.querySelectorAll('.cr-card'))item.classList.add('crewBlock')
  }
  select.onchange=()=>document.getElementById('tab-'+select.value).click()
  current()
  if(select.value==='pcchart')document.getElementById('pcChartItem').dispatchEvent(new Event('change'))
  const synchronize=()=>{
   current()
   const id=select.value
   parent.postMessage({crewTab:id==='home'?'_crew':'_crew-'+id},'*')
  }
  const observer=new MutationObserver(synchronize)
  for(const panel of document.querySelectorAll('.cr-panel'))observer.observe(panel,{attributes:true,attributeFilter:['hidden']})
 }
 function guest(){
  if(['home','login','chooser'].includes(surface)){
   const box=document.querySelector('.index,.card,form')
   const header=node('div','welcome')
   for(const el of box.querySelectorAll(':scope > :is(.mark,.brand,h1,.sub)'))header.append(el)
   const controls=node('div','accessActions')
   controls.append(...box.childNodes)
   box.append(header,controls)
   if(surface==='login')header.append(shortcut('Open captions','_chooser'))
   if(surface==='home'){
    document.querySelector('form button').onclick=e=>{e.preventDefault();parent.postMessage({page:'_login'},'*')}
    document.querySelector('form a').href='/admin#account'
   }
  }
  if(surface==='tally'){
   const board=node('nav','cameraChoices')
   board.setAttribute('aria-label','Select a camera')
   for(const [n,label] of ['Wide','Stage left','Lectern'].entries()){
    const b=node('button','',label)
    b.setAttribute('aria-pressed',String(Number(document.body.dataset.camera)===n+1))
    b.onclick=()=>{const url=new URL(location);url.searchParams.set('camera',String(n+1));location.assign(url)}
    board.append(b)
   }
   document.body.prepend(board)
  }
  if(['translation','transcription','both','present','screen','overlay'].includes(surface)){
   const bar=document.querySelector('.bar')
   if(bar)bar.setAttribute('aria-label','Caption controls')
   for(const pane of document.querySelectorAll('.pane')){
    const feed=pane.querySelector('.feed')
    if(!feed)continue
    const label=pane.querySelector('.pane-label')||node('div','pane-label')
    if(!label.isConnected)pane.prepend(label)
    const sync=()=>{label.textContent=feed.dataset.stream==='transcription'?'English':document.querySelector('#langPicker')?.selectedOptions[0]?.textContent||'Spanish'}
    sync()
    document.getElementById('langPicker')?.addEventListener('change',sync)
    new MutationObserver(sync).observe(feed,{attributes:true,attributeFilter:['data-lang','lang']})
   }
  }
 }
 document.addEventListener('DOMContentLoaded',()=>{
  if(surface==='admin')operator()
  else if(surface==='crew')phone()
  else guest()
  root.dataset.ready='yes'
 })
})()

// No microphone, LiveKit session or phone registration in the design gallery.
if(document.documentElement.dataset.surface==='crew'){
 const byId=id=>document.getElementById(id)
 const talk=byId('icTalk'),latch=byId('icLatch'),mute=byId('icMuteAll')
 byId('ic').hidden=false
 byId('icProd').textContent='Sunday service'
 byId('icLocal').textContent='Rehearsal · Microphone off'
 byId('icMyEmpty').hidden=false
 const channels=['Production','Camera team','Stage']
 let destination=channels[0],held=false,latched=false,muted=false
 function paint(){
  byId('icTo').textContent=(held||latched?'Talking to ':'Ready for ')+destination
  for(const [b,state] of [[talk,held||latched],[latch,latched],[mute,muted]])b.setAttribute('aria-pressed',String(state))
  for(const b of byId('icChannels').children)b.setAttribute('aria-pressed',String(destination===b.textContent))
 }
 for(const channel of channels){
  const b=document.createElement('button')
  b.textContent=channel
  b.onclick=()=>{destination=channel;held=latched=false;paint()}
  byId('icChannels').append(b)
 }
 talk.disabled=latch.disabled=false
 talk.onpointerdown=e=>{talk.setPointerCapture(e.pointerId);held=true;paint()}
 talk.onpointerup=talk.onpointercancel=talk.onlostpointercapture=()=>{held=false;paint()}
 document.addEventListener('keydown',e=>{
  if(byId('panel-intercom').hidden||e.code!=='Space'||e.target.closest('input,select,textarea,button:not(#icTalk)'))return
  e.preventDefault();held=true;paint()
 })
 document.addEventListener('keyup',e=>{if(e.code==='Space'){held=false;paint()}})
 latch.onclick=()=>{latched=!latched;paint()}
 mute.onclick=()=>{muted=!muted;paint()}
 window.addEventListener('blur',()=>{held=latched=false;paint()})
 paint()
}
