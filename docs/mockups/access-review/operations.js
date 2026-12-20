for(const group of new Set(all.map(row=>row[2]))){
 const section=document.createElement('optgroup')
 section.label=group
 for(const [id,,category] of all)if(category===group)section.append(new Option(screens[id],id))
 $('screenSelect').append(section)
}
$('screenSelect').onchange=e=>go(e.target.value)
const zones=[{"id":"America/New_York","label":"Eastern"},{"id":"America/Chicago","label":"Central"},{"id":"America/Denver","label":"Mountain"},{"id":"America/Phoenix","label":"Mountain – Arizona (no DST)"},{"id":"America/Los_Angeles","label":"Pacific"},{"id":"America/Anchorage","label":"Alaska"},{"id":"Pacific/Honolulu","label":"Hawaii"}]
const displayPrefs={font:40,history:40,zone:0,idle:1,force:10}
let draft={...displayPrefs},displayStep=0,showSpanish=false
function stamp(t,zone=displayPrefs.zone){
 return new Intl.DateTimeFormat('en-US',{month:'short',day:'numeric',year:'numeric',hour:'numeric',minute:'2-digit',timeZone:zones[zone].id}).format(t)
}
function numeric(key,label,min,max,step){
 return `<label>${label}<input class="wide" required type="number" min="${min}" max="${max}" step="${step}" data-pref="${key}" value="${draft[key]}"><small>${min} – ${max}</small></label>`
}
let viewerDesign=null
function displayView(mode){
 return `<div class="between appearanceBar"><h1>Appearance & tuning</h1>
 <div class="row">${choices('appearanceTab',['Caption design','Viewer & timing'],0)}${btn('go-audit','Audit log →','hide')}</div></div>
 ${fullStudy(mode)}<div id="tuning" hidden></div>`
}
function switchDisplayTab(settings){
 const pane=$('tuning')
 if(!settings&&pane.querySelector('form')&&!$('displayForm').reportValidity())return
 document.querySelector('.studyFrame').hidden=!!settings
 pane.hidden=!settings
 document.querySelectorAll('[data-act^="appearanceTab"]').forEach((button,i)=>{
  button.classList.toggle('on',settings===i)
  button.setAttribute('aria-pressed',String(settings===i))
 })
 if(settings)renderTuning()
}
function renderTuning(){
 $('tuning').innerHTML=tuningView(current)
 $('displayForm').querySelectorAll('[data-act^=editPref]').forEach((button,i)=>button.setAttribute('aria-pressed',String(i===displayStep)))
}
function tuningView(mode){
 const size=`<section class="panel stack"><h3>Viewer display</h3><div class="two">${numeric('font','Font size (px)',16,160,1)}${numeric('history','History lines per stream',1,500,1)}</div><small>Viewers see the new size on reload.</small></section>`
 const zone=`<section class="panel stack"><h3>Relay clock</h3><label>Time zone<select class="wide" data-pref="zone">${zones.map((z,i)=>`<option value="${i}" ${i===draft.zone?'selected':''}>${z.label}</option>`).join('')}</select></label><strong id="wallClock"></strong><small>Used for schedules, signage, boards, call times and YouTube.</small></section>`
 const timing=`<section class="panel stack"><h3>Caption line breaks</h3><div class="two">${numeric('idle','After silence (s)',0.2,10,0.1)}${numeric('force','Force after (s)',1,60,0.5)}</div><small>Relay waits for a sentence ending and silence. At the time limit it breaks at a whole word. In-progress text stays visible.</small><small class="amber">Timing changes restart live sessions.</small></section>`
 const preview=`<section class="panel stack"><div class="between"><h3>Viewer preview</h3>${choices('sampleLang',['English','Spanish'],+showSpanish)}</div>
 ${viewerDesign?'<iframe class="viewerCanvas" id="tunedPreview" title="Applied viewer design"></iframe>':'<div class="screenSample"><div id="displaySample"></div></div>'}<div class="between"><small id="previewInfo"></small><small>${viewerDesign?'Applied design':'Scaled to a 960 px viewer'}</small></div></section>`
 const timeline=`<section class="panel stack"><div class="between"><h3>Sample line breaks</h3><small>1.2 s pause after “today.”</small></div><div id="lineSample"></div></section>`
 const save=`<div class="between applyBar"><small id="prefState"></small><div class="row">${btn('resetPrefs','Revert')}<button type="submit" class="primary">Save changes</button></div></div>`
 const content=[size+preview,timing+timeline,zone][displayStep]
 const body=`${choices('editPref',['Viewer display','Line breaks','Relay clock'],displayStep)}<div class="${displayStep===2?'stack':'two'}">${content}</div>`
 requestAnimationFrame(paintSettings)
 return `<div class="${mode===1?'focus':''}"><form id="displayForm" class="stack displayMode${mode}">${body}${save}</form></div>`
}
function paintSettings(){
 if(!$('prefState'))return
 $('prefState').textContent=Object.keys(draft).some(k=>draft[k]!==displayPrefs[k])?'Unsaved changes':'Saved in rehearsal'
 if($('wallClock'))$('wallClock').textContent=stamp(Date.now(),draft.zone)
 if($('tunedPreview')){
  const url=viewerCanvas(showSpanish?'translation':'transcription','SPANISH',draft.font)
  if($('tunedPreview').getAttribute('src')!==url)$('tunedPreview').src=url
  $('previewInfo').textContent=`${draft.font} px · ${draft.history} lines kept`
 }
 if($('displaySample')){
  $('displaySample').textContent=spoken[+showSpanish][2]
  $('displaySample').style.fontSize=Math.max(16,Math.min(160,draft.font))/9.6+'cqw'
  $('previewInfo').textContent=`${draft.font} px · ${draft.history} lines kept`
 }
 if($('lineSample')){
  const box=$('lineSample')
  box.replaceChildren()
  const words='It’s good to be together today. Please turn with me to the book of John.'.split(' ')
  let last=0,t=0
  words.forEach((w,i)=>{
   t+=0.42
   if(t>=draft.force||(i===5&&draft.idle<=1.2)||i===words.length-1){
    const line=document.createElement('div')
    line.textContent=words.slice(last,i+1).join(' ')
    box.append(line);last=i+1;t=0
   }
   if(i===5&&last!==6)t+=1.2
  })
 }
}
function applySettings(){
 const restart=displayPrefs.idle!==draft.idle||displayPrefs.force!==draft.force
 if(viewerDesign&&displayPrefs.font!==draft.font){
  const settings=new URLSearchParams(viewerDesign)
  settings.set('font',draft.font)
  viewerDesign=settings.toString()
  document.querySelector('.studyFrame').contentWindow.postMessage({viewerFont:draft.font},'*')
 }
 Object.assign(displayPrefs,draft)
 if(restart&&live)tick=0
 noteEvent('Settings','Changed appearance and timing',`${draft.font} px · ${draft.history} lines · ${zones[draft.zone].label} · ${draft.idle} s / ${draft.force} s`)
 modal.close();paintSettings();message(restart&&live?'Saved · Simulated sessions restarted':'Saved for this rehearsal')
}
document.addEventListener('input',e=>{
 if(!e.target.dataset.pref)return
 draft[e.target.dataset.pref]=Number(e.target.value)
 paintSettings()
})
document.addEventListener('submit',e=>{
 if(e.target.id!=='displayForm')return
 e.preventDefault()
 if(live&&(draft.idle!==displayPrefs.idle||draft.force!==displayPrefs.force))return show('Restart live sessions?',`<p>Saving these line breaks restarts the simulated caption sessions.</p>${btn('applyPrefs','Save and restart','primary')}`)
 applySettings()
})
const actors=['Alex Morgan','Jamie Chen','Elena Ruiz','System']
const examples=[
 ['Captions','Started capture','Sunday service',1],
 ['Settings','Updated target languages','Spanish and French',0],
 ['Sign-ins','Sign-in failed','Incorrect password',3],
 ['Overlays','Edited a named overlay','Auditorium · Spanish',2],
 ['Recordings','Downloaded a recording','Band rehearsal',1],
 ['Users','Changed user role','Sam Rivera · Operator',0],
 ['Sign-ins','Signed in','Trusted browser',1],
 ['Modules','Enabled integration','ProPresenter',2],
 ['Panels','Paired a panel','Stage left',0],
 ['Schedules','Updated schedule','Sunday service',2],
 ['API tokens','Created API token','Stage timer',1],
 ['Alerts','Sent a test alert','Band display',0],
 ['Trusted devices','Trusted a browser','Lobby iPad',2],
 ['Own account','Changed PIN','Crew',1],
 ['Other changes','Updated timer','Service countdown',0],
 ['First-run setup','Finished setup','Main auditorium',0]
]
let eventId=0
function makeEvent(kind,summary,target,who=0,at=Date.now()){
 return {id:++eventId,kind,summary,target,who,at,ip:'192.0.2.'+[10,21,45,93][who],device:['Booth Mac','Stage iPad','Office Mac','Lobby browser'][who],via:kind==='Other changes'?'API token · Stage timer':'Web GUI'}
}
const events=Array.from({length:76},(_,i)=>makeEvent(...examples[i===75?15:i%15],Date.now()-(3+i*9+i*i*17)*60000))
function noteEvent(...args){events.unshift(makeEvent(...args))}
const filtersLog={who:'',kind:'',days:'',search:''}
let limitLog=12,selectedLog=1
function eventView(mode){
 const select=(key,label,options)=>`<select aria-label="${label}" data-log="${key}"><option value="">${label}</option>${options.map(([v,l])=>`<option value="${v}" ${filtersLog[key]===String(v)?'selected':''}>${l}</option>`).join('')}</select>`
 const tools=`<div class="logTools row">${select('who','Everyone',actors.map((a,i)=>[i,i===3?'Relay or signed out':a]))}${select('kind','Everything',[...new Set(events.map(x=>x.kind))].sort().map(k=>[k,k]))}${select('days','All kept',[[1,'Last 24 hours'],[7,'Last 7 days'],[30,'Last 30 days']])}<input type="search" id="eventSearch" placeholder="Search activity…" aria-label="Search activity" maxlength="100">${btn('clearLog','Reset')}</div>`
 requestAnimationFrame(()=>{if($('eventSearch'))$('eventSearch').value=filtersLog.search})
 return `<div class="${mode===1?'focus':''}">${heading('Audit log','<small>Newest first · 90 days retained</small>')}${tools}<div id="eventResults">${eventResults(mode)}</div></div>`
}
function actorName(x){return x.who===3?'Nobody signed in':actors[x.who]}
function eventDetails(x){
 const rows=[['When',stamp(x.at)],['Person',actorName(x)],['Username',x.who===3?'—':actors[x.who].split(' ')[0].toLowerCase()],['Target',x.target],['From',x.ip],['Device',x.device],['With',x.via]]
 return `<div class="stack"><span class="${x.who===3?'amber':'green'}">${x.kind}</span><h2>${x.summary}</h2>${rows.map(([a,b])=>`<div class="between"><small>${a}</small><span>${b}</span></div>`).join('')}</div>`
}
function eventResults(mode){
 const {who,kind,days,search}=filtersLog
 const filtered=events.filter(x=>(!who||String(x.who)===who)&&(!kind||x.kind===kind)&&(!days||Date.now()-x.at<=Number(days)*86400000)&&[actorName(x),x.summary,x.target,x.ip,x.device,x.via,x.kind].join(' ').toLowerCase().includes(search.trim().toLowerCase()))
 const batch=filtered.slice(0,limitLog)
 if(!batch.length)return '<p class="pad">No matching events. Try another search or reset the filters.</p>'
 const selected=batch.find(x=>x.id===selectedLog)||batch[0]
 const list=batch.map(x=>{
  const info=`<small>${stamp(x.at)}</small><strong class="${x.who===3?'amber':''}">${x.summary}</strong><span>${actorName(x)}</span>`
  if(mode===1)return `<details class="panel"><summary>${x.summary}<small>${actorName(x)} · ${stamp(x.at)}</small></summary><hr>${eventDetails(x)}</details>`
  if(mode===2)return btn('event'+x.id,`<span class="kicker">${x.kind}</span>${info}<small>${x.ip} · ${x.device}</small>`,'stack eventCard')
  return btn('event'+x.id,info,'eventRow '+(selected===x?'on':''))
 }).join('')
 const results=`<div class="${mode===2?'three':'stack logStack'}">${list}</div>`
 return `<div class="between pad"><small>${batch.length} of ${filtered.length} events</small><small>${filtered.filter(x=>x.who===3).length} failed sign-ins</small></div>${mode?results:`<div class="split">${results}<aside class="panel hide logDetail">${eventDetails(selected)}</aside></div>`}${filtered.length>limitLog?btn('older','Show older','wide top'):''}`
}
document.addEventListener('input',e=>{
 if(e.target.id==='eventSearch')filtersLog.search=e.target.value
 else if(e.target.dataset.log)filtersLog[e.target.dataset.log]=e.target.value
 else return
 limitLog=12
 $('eventResults').innerHTML=eventResults(current)
 stage.parentElement.scrollTop=0
})
document.addEventListener('click',e=>{
 const a=e.target.closest('[data-act]')?.dataset.act||''
 const n=Number(a.match(/\d+$/)?.[0])
 switch(a.replace(/\d+$/,'')){
 case 'appearanceTab':return switchDisplayTab(n)
 case 'resetPrefs':draft={...displayPrefs};return renderTuning()
 case 'sampleLang':showSpanish=!!n;paintSettings();document.querySelectorAll('[data-act^=sampleLang]').forEach((b,i)=>b.classList.toggle('on',i===n));return
 case 'editPref':
  if(!$('displayForm').reportValidity())return
  displayStep=n
  renderTuning()
  return $('displayForm').querySelector('[aria-pressed=true]').focus({preventScroll:true})
 case 'applyPrefs':return applySettings()
 case 'clearLog':Object.keys(filtersLog).forEach(k=>filtersLog[k]='');limitLog=12;break
 case 'older':limitLog+=12;$('eventResults').innerHTML=eventResults(current);return
 case 'event':selectedLog=n
 if(current===2||innerWidth<=780)return show('Event details',eventDetails(events.find(x=>x.id===n)))
 $('eventResults').innerHTML=eventResults(current);revealDetails('.logDetail');return
 default:return
 }
 refresh()
})

function applyDesign(queryString){
 const q=new URLSearchParams(queryString)
 if(!Object.hasOwn(broadcastOptions.presets,q.get('preset')))return
 viewerDesign=q.toString()
 const preset=broadcastOptions.presets[q.get('preset')]
 const font=Number(q.get('font')||preset.font||broadcastOptions.defaults.font)
 if(Number.isFinite(font)&&font>=16&&font<=160)draft.font=displayPrefs.font=font
 noteEvent('Settings','Applied viewer appearance',preset.label+' · '+displayPrefs.font+' px')
 message('Design applied to Viewer links · '+preset.label)
}
function viewerCanvas(stream,lang,font=displayPrefs.font){
 const q=new URLSearchParams(viewerDesign)
 q.set('demo','1')
 q.set('stream',stream)
 q.set('font',font)
 q.set('lang',lang||'')
 if(stream==='both')q.set('lang2','')
 return 'studies/canvas.html?'+q+'#viewer'
}
