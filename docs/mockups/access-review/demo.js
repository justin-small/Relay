const $ = id => document.getElementById(id)
const screens = {health:'Session health',urls:'Viewer links',modules:'Modules',users:'Users',network:'Network',ppcontrol:'ProPresenter',targets:'Target languages',blocklist:'Blocked words',overlay:'Broadcast overlay',recordings:'Recordings & export',appearance:'Appearance & tuning',audit:'Audit log',screens:'Screens',schedules:'Schedules',automation:'Automation'}
const defaults=Object.fromEntries(all.map(([id])=>[id,studyLayout(id)]))
const additional=new Set()
for(const [id,title,group] of all){
 if(Object.hasOwn(screens,id))continue
 screens[id]=group==='Crew phone' && id!=='_crew'?'Crew / '+title:title
 additional.add(id)
}
const requestedPage = new URLSearchParams(location.search).get('page')
let page = Object.hasOwn(screens,requestedPage) ? requestedPage : 'health'
const aliases={screens:"display TV place flash signage",schedules:"weekly start stop window",automation:"trigger rule action rehearsal",recordings:"zip download transcript",appearance:"font time zone silence",audit:"history sign-in changes",overlay:"obs browser source lower third",blocklist:"filter phrases redact",users:"people roles devices tokens",ppcontrol:"slides playlist next cue",health:"check sound no audio start stop stream",urls:"share captions qr code viewer audience",panels:"pair a panel firmware",modules:"enable integrations connections",network:"pre-service check wifi ports",targets:"languages add translation"}
let lastMode=-1,live=true, checked=false, language=0, destination=0, network=0, selected=1, filter=0, query='', timer
const modal=$('modal')
const feeds=['Translation','Transcription','Both languages','Chooser page','Room display','Broadcast overlay']
const paths=['translation','transcription','both','','screen','overlay']
const descriptions=['Spanish captions','English captions','English and Spanish','Let viewers choose','Full-screen kiosk','Browser source for a switcher']
const states=['All','Needs setup','Ready','Off','Idle','Error']
const mods=catalog.map(m=>{
 const ready=['propresenter','unifi'].includes(m.id)
 const state=ready?2:({warn:1,ok:2,idle:4,error:5})[m.health.state]
 return {...m,state:['signage','signage_web','dante','reaper','youtube','dmx'].includes(m.id)?3:state,
  previous:state,hint:ready?'Connected to the auditorium.':m.health.detail||'Idle · Waiting for activity.'}
})
function btn(action,label,cls=''){return `<button type="button" class="${cls}" data-act="${action}">${label}</button>`}
function choices(action,labels,active){return '<div class="bar">'+labels.map((s,i)=>btn(action+i,s,active===i?'on':'')).join('')+'</div>'}
function heading(title,action=''){return `<div class="between top"><h1>${title}</h1>${action}</div>`}
function transport(){return btn('transport',live?'■　Stop stream':'▶　Start stream',live?'danger':'primary')}
function status(){return `<span class="${live?'green':'muted'}">●　${live?'Live':'Stopped'}</span>`}
function wave(){return '<div class="wave" aria-label="Sample input waveform">'+Array.from({length:84},(_,i)=>`<i style="height:${Math.round(6+70*Math.abs(Math.sin(i*1.7)*Math.cos(i*.29)*Math.sin(i*.08)))}%"></i>`).join('')+'</div>'}
function check(){return btn('check',checked?(signal?'Signal detected. Retest':'No sound. Retest'):'Check audio')}
function net(){return choices('net',networks,network)}
function feedSelect(){return '<label>Viewer destination<select id="feed">'+feeds.map((s,i)=>`<option ${i===destination?'selected':''}>${s}</option>`).join('')+'</select></label>'}
function icon(i){return '<span class="icon">'+names[i].slice(0,2).toUpperCase()+'</span>'}
function state(i){return `<span class="${['','amber','green','muted','muted','amber'][mods[i].state]}">${states[mods[i].state]}</span>`}
function detail(i){
 const m=mods[i],off=m.state===3
 const related=m.uses.map(x=>mods.findIndex(o=>o.id===x.id)).filter(j=>j>=0)
 const settings=m.id==='unifi'?[{id:'network',title:'Network'}]:m.pages
 const links=settings.map(({id,title})=>screens[id]?btn('go-'+id,title):
  `<a class="btn" href="index.html#${id==='signageweb'?'signage':id}" target="_blank" rel="noopener">${title} · Preview ↗</a>`).join('')
 return `<div class="stack"><div class="between">${icon(i)}<small>v${m.version}</small></div>
 <div><h2>${m.name}</h2><p>${m.summary}</p>${state(i)}<small>${off?'Disabled for this venue.':m.hint}</small></div>
 ${off?'':`<div><h3>Settings</h3><div class="row">${links}</div></div>
 <div class="row">${m.has_test?btn('test'+i,'Test connection','primary'):''}
 ${[1,4,5].includes(m.state)?btn('setup'+i,'Simulate setup'):''}</div>
 <output aria-live="polite">${m.result||''}</output>`}
 ${m.guide?`<a href="${m.guide}" target="_blank" rel="noopener">Setup guide ↗</a>`:''}
 ${related.length?`<div><h3>Works with</h3><div class="row">${related.map(j=>btn('open'+j,mods[j].name+' · '+(mods[j].state===3?'Off':'On'))).join('')}</div></div>`:''}
 ${btn('toggle'+i,off?'Enable module':'Disable module',off?'primary':'')}</div>`
}
function filters(){
 return `<div class="between top"><input type="search" id="find" aria-label="Find a module" placeholder="Search 34 modules…">${choices('filter',states.map((s,j)=>s+' '+mods.filter(m=>!j||m.state===j).length),filter)}</div>`
}
function results(mode){
 const ids=mods.map((_,i)=>i).filter(i=>(!filter||mods[i].state===filter)&&[mods[i].name,mods[i].id,mods[i].summary].join(' ').toLowerCase().includes(query.toLowerCase()))
 if(!ids.length)return '<p>No matching modules. Try another name or choose All.</p>'
 if(!ids.includes(selected))selected=ids[0]
 const rows=ids.map(i=>mode===2?`<div class="line">${icon(i)}<strong class="grow">${names[i]}</strong>${state(i)}<small class="grow hide">${'v'+mods[i].version+' · '+mods[i].summary}</small>${btn('open'+i,'Manage')}</div>`:
 btn((mode?'open':'select')+i,icon(i)+'<span>'+names[i]+'<small>'+state(i)+'</small></span>','tile '+(mode===0&&i===selected?'on':''))).join('')
 return mode===0?`<div class="split"><div class="stack" style="gap:6px">${rows}</div><section class="panel hide moduleDetails">${detail(selected)}</section></div>`:mode===1?`<div class="two">${rows}</div>`:`<section class="panel">${rows}</section>`
}
function render(i){
 if(i!==lastMode){query="";stage.parentElement.scrollTop=0;lastMode=i}
 $('screenSelect').value=page
 $('originalLink').href='index.html#'+page
 window.syncSidebar?.()
 $('galleryLink').href='index.html?screen='+page+'&layout='+(i+1)+'#collection'
 document.querySelectorAll('[data-page]').forEach(b=>b.classList.toggle('on',b.dataset.page===page))
 if(additional.has(page)){
  const surface=page.startsWith('_crew')?'crew':page.startsWith('_')?page.slice(1):'admin'
  const anchor=surface==='crew'?page.slice(6)||'home':page
  return `<iframe class="studyFrame" allow="camera 'none'; microphone 'none'; geolocation 'none'" title="${screens[page]}" src="collection/${surface}.html?mode=${i}#${anchor}"></iframe>`
 }
 const studies={screens:fullStudy,schedules:fullStudy,automation:fullStudy,audit:eventView,appearance:displayView,recordings:recordView,targets:languageView,blocklist:wordView,overlay:fullStudy,health:sessionView,urls:sharingView,users:fullStudy,network:fullStudy,ppcontrol:fullStudy}
 return `${page==='urls'?btn('certificate','Operator access'):''}`+(Object.hasOwn(studies,page)?studies[page](i):[consoleView,focusView,gridView][i]())
}
const variants=[0,1,2].map(i=>()=>render(i))
function refresh(){stage.innerHTML=render(current);if($('find'))$('find').value=query}
function go(id){
 modal.close()
 if(!Object.hasOwn(screens,id)){location.href='index.html#'+id;return}
 page=id
 const url=new URL(location);url.searchParams.set('page',page);history.replaceState(null,'',url)
 setActive(defaults[page]-1);stage.parentElement.scrollTo(0,0)
}
function message(s){clearTimeout(timer);$('toast').textContent=s;$('toast').hidden=false;timer=setTimeout(()=>$('toast').hidden=true,2300)}
function show(title,html){
 modal.innerHTML=`<div class="between"><h2>${title}</h2>${btn('close','Close')}</div><hr>${html}`
 if(!modal.open)modal.showModal()
 modal.scrollTop=0
}
function jump(){
 show('All pages','<input id="lookup" class="wide" type="search" placeholder="Find a screen or task…" aria-label="Search screens"><p>Search all operator, viewer and crew designs.</p><div id="matches"></div>')
 const lookup=$('lookup')
 lookup.oninput=()=>{$('matches').innerHTML=all.filter(x=>[...x.slice(1,4),aliases[x[0]]].join(' ').toLowerCase().includes(lookup.value.toLowerCase())).map(([id,title,g])=>btn('go-'+id,title+'<small>'+g+'</small>','pick')).join('')||'No matches'}
 lookup.oninput();lookup.focus()
}
$('jump').onclick=jump
document.addEventListener('keydown',e=>{
 if((e.metaKey||e.ctrlKey)&&e.key.toLowerCase()==='k'){e.preventDefault();jump()}
 if(modal.open)e.stopImmediatePropagation()
 if(e.key==='Enter'&&e.target.id==='lookup'){e.preventDefault();$('matches').querySelector('button')?.click()}
})
document.addEventListener('input',e=>{
 if(e.target.id==='find'){query=e.target.value;$('results').innerHTML=results(current)}
 if(e.target.id==='feed'){destination=e.target.selectedIndex;refresh()}
})
document.addEventListener('click',async e=>{
 const b=e.target.closest('button')
 if(!b)return
 if(b.dataset.page)return go(b.dataset.page)
 const a=b.dataset.act
 if(!a)return
 if(a.startsWith('go-'))return go(a.slice(3))
 const n=Number(a.match(/\d+$/)?.[0])
 switch(a.replace(/\d+$/,'')){
 case 'close':return modal.close()
 case 'transport':if(live)return show('Stop the stream?','<p>Captions, translation and linked modules will stop for 24 simulated viewers.</p>'+btn('stop','Stop stream','danger'));live=true;beginRun();break
 case 'stop':finishRun();live=false;tick=0;modal.close();break
 case 'check':return audioCheck()
 case 'signal':signal=!signal;refresh();return audioCheck()
 case 'net':network=n;break
 case "dest":destination=n;refresh();if(innerWidth<=780)document.querySelector(".qr").parentElement.scrollIntoView({block:"nearest"});return
 case 'copy':return copyAddress(link(n),feeds[n]+' · '+networks[network])
 case 'expand':return show(feeds[n],qrCard(n,true))
 case 'preview':return preview(n)
 case 'panelCopy':return copyAddress(panelURLs[n],'operator URL')
 case 'fingerprint':return copyAddress(fingerprint,'sample fingerprint')
 case 'certificate':$('certificate').open=true;$('certificate').scrollIntoView({block:'start'});$('certificate').querySelector('summary').focus();return
 case 'operator':return go('health')
 case 'filter':filter=n;break
 case 'select':selected=n;if(innerWidth>780){$('results').innerHTML=results(current);revealDetails('.moduleDetails');return}
 case 'open':return show('Module details',detail(n))
 case 'test':{
  const m=mods[n]
  m.result='Simulated test · '+(m.state===2?'Connection successful.':'No connection. '+m.hint)
  b.closest('.stack').querySelector('output').textContent=m.result
  return
 }
 case 'toggle':{
  const m=mods[n]
  if(m.state!==3){m.previous=m.state;m.state=3}else m.state=m.previous
  m.result='';modal.close();message(m.name+' · '+states[m.state]);break
 }
 case 'setup':Object.assign(mods[n],{state:2,hint:'Connected',result:''});modal.close();message(names[n]+' connected');break
 default:return
 }
 refresh()
})

let sourceLibrary=null
function fullStudy(mode){
 const builder=page==='overlay'||page==='appearance'
 const params=new URLSearchParams({mode})
 if(builder){
  params.set('live',live&&captions?[...enabled].join(','):'')
  params.set('surface',page)
 }
 return '<iframe class="studyFrame" title="'+screens[page]+' rehearsal" src="studies/'+(builder?'overlay':page)+'.html?'+params+(['users','automation','screens','schedules'].includes(page)?'#'+page:'')+'"></iframe>'
}
window.addEventListener('message',event=>{
 if(event.source!==document.querySelector('.studyFrame')?.contentWindow)return
 if(['screens','automation','schedules'].includes(page)){
  if(event.data==='showReady')event.source.postMessage({showState,zone:zones[displayPrefs.zone],planning:mods.find(m=>m.id==='planning_center')?.state!==3},'*')
  if(event.data?.showUpdate){
   showState=event.data.showUpdate
   event.ports[0]?.postMessage('saved')
  }
 }
 if(page==='appearance'||page==='overlay'){
  if(event.data==='builderReady')event.source.postMessage({initBuilder:true,library:sourceLibrary,design:page==='appearance'?viewerDesign:null},'*')
  if(event.data?.library)sourceLibrary=event.data.library
  if(page==='appearance'&&typeof event.data?.applyDesign==='string')applyDesign(event.data.applyDesign)
 }
 if(page.startsWith('_crew')&&extra.some(([id,,group])=>group==='Crew phone'&&id===event.data?.crewTab)){
  page=event.data.crewTab
  $('screenSelect').value=page
  $('originalLink').href='index.html#'+page
  window.syncSidebar?.()
  $('galleryLink').href='index.html?screen='+page+'&layout='+(current+1)+'#collection'
  const address=new URL(location)
  address.searchParams.set('page',page)
  history.replaceState(null,'',address)
  const frame=document.querySelector('.studyFrame')
  frame.title=screens[page]
 }
 if([1,2].includes(event.data))setActive(modes[event.data-1])
 if(event.data==='directory')jump()
 if(event.data?.page && all.some(row=>row[0]===event.data.page))go(event.data.page)
})

function revealDetails(selector){
 const pane=stage.querySelector(selector)
 if(pane && pane.getBoundingClientRect().top<stage.parentElement.getBoundingClientRect().top)
  pane.scrollIntoView({block:'start'})
}
