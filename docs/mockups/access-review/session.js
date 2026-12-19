let captions=true,signal=true,following=true,tick=0
const translations=['English','Spanish','French']
const spoken=[
 ['Good morning, everyone.','It’s good to be together today.','Please turn with me to the book of John.','Our reading this morning is from chapter fifteen.','Let’s take a moment to reflect.','What does it mean to stay connected?','Think about the people who helped you grow.','This week, make time for someone who needs you.'],
 ['Buenos días a todos.','Qué bueno estar juntos hoy.','Abran conmigo el libro de Juan.','La lectura de hoy es del capítulo quince.','Tomemos un momento para reflexionar.','¿Qué significa seguir conectados?','Piensen en quienes les ayudaron a crecer.','Esta semana, dediquen tiempo a alguien que los necesite.'],
 ['Bonjour à tous.','Quel plaisir de nous retrouver aujourd’hui.','Ouvrez avec moi le livre de Jean.','Ce matin, nous lisons le chapitre quinze.','Prenons un moment pour réfléchir.','Que signifie rester en lien ?','Pensez aux personnes qui vous ont aidé à grandir.','Cette semaine, prenez du temps pour une personne qui a besoin de vous.']
]
function activeFeed(){return live&&captions&&signal}
function feedState(){return !live?'Stream stopped':!captions?'Captions off':!signal?'Waiting for sound':'Live'}
function historyText(l){
 if(!activeFeed())return `<p>${feedState()}</p>`
 return Array.from({length:Math.min(displayPrefs.history,tick+3)},(_,i)=>`<div class="${i===Math.min(displayPrefs.history-1,tick+2)?'latest':''}">${filteredSample(spoken[l][(Math.max(0,tick+3-displayPrefs.history)+i)%8])}</div>`).join('')
}
function transcript(l=language){
 return `<section class="panel stack"><div class="between"><h3>${translations[l]} ${l?'translation':'source'}</h3><small class="${activeFeed()?'green':''}">${feedState()}</small></div>
 <div class="history" role="log" tabindex="0" aria-label="${translations[l]} transcript" data-stream="${l}">${historyText(l)}</div></section>`
}
function feedsBar(mode){
 return `<div class="between"><label class="inline">${mode===2?'Translation':'Watch'}<select id="feedSel">${mode===2&&!enabled.size?'<option>None enabled</option>':''}${translations.map((s,i)=>(i===0?mode===2:!enabled.has(s))?'':`<option value="${i}" ${(mode===2&&!language?firstTranslation():language)===i?'selected':''}>${s}</option>`).join('')}</select></label>
 <label class="inline"><input type="checkbox" id="feedScroll" ${following?'checked':''}>Auto-scroll</label>${btn('go-targets','Target languages')}${status()}</div>`
}
function sessions(){
 return `<section class="panel"><div class="between"><h3>Sessions</h3><small>Rehearsal · Sample costs</small></div><div class="sessionRows"><table><thead><tr>${['Session','State','Last delta','Retries','Audio dropped','Cost'].map(x=>`<th>${x}</th>`).join('')}</tr></thead><tbody>
 ${!live||!captions?`<tr><td colspan="6">${feedState()}</td></tr>`:translations.map((s,i)=>i&&!enabled.has(s)?'':`<tr><td>${s} · ${i?'Translation':'Source'}</td><td class="${signal?'green':'amber'}">${signal?'Running':'No input'}</td><td>${signal?'1 s ago':'—'}</td><td>0</td><td>0 ms</td><td>$${([0.84,0.09,0.08][i]??0.08).toFixed(2)}</td></tr>`).join('')}
 </tbody></table></div></section>`
}
function sessionControl(){
 return `<div class="sessionControl"><label class="inline"><input type="checkbox" id="captionsToggle" ${captions?'checked':''}>Run captions and translation with Start</label><small>2 modules follow Start and Stop. Stopping ends billed API usage.</small></div>`
}
function audioCheck(){
 checked=true
 const steps=[
 ['Caption input',signal?'Speech detected at −12 dBFS.':'No samples received.'],
 ['Booth mix · Lane 1',signal?'Signal reaches the caption bus.':'The lane is patched, but its input is silent.'],
 ['Audio interface · Input 1',signal?'Input active at 48 kHz.':'No signal at the source. Check the console send, mute and cable.']
 ]
 show('No sound?',`<div class="between"><h2 class="${signal?'green':'amber'}">${signal?'Sound reaches Relay':'No input signal'}</h2>${btn('signal',signal?'Simulate silence':'Restore signal')}</div>${signal?wave():''}${steps.map(([a,b],i)=>`<div class="item"><strong>${i+1}　${a}</strong><p>${b}</p></div>`).join('')}${btn('check','Check again','primary')}`)
}
function sessionView(mode){
 if(language&&!enabled.has(translations[language]))language=0
 const meters=`<div class="panel"><div class="between"><h3>Booth mix · Input 1</h3>${check()}</div>${signal?wave():'<p class="amber">No signal at the audio interface.</p>'}</div>`
 const viewers=`<div class="panel stack"><small>Viewing now</small><h2 class="big">${live?24:0}</h2>${btn('go-urls','Share captions')}</div>`
 const headingRow=heading(['Session health','Run captions','Session monitor'][mode],transport())
 const log=`<div class="stack">${feedsBar(mode)}${transcript()}</div>`
 let body
 if(mode===2)body=`<div class="three">${meters}${viewers}<div class="panel stack"><small>Audio dropped · Retries</small><h2 class="big">0 ms · 0</h2>${btn('go-modules','Modules')}</div></div>${feedsBar(2)}<div class="two">${transcript(0)}${enabled.size?transcript(language||firstTranslation()):'<section class="panel">No translations enabled.</section>'}</div>`
 if(mode===0)body=`<div class="split">${log}<div class="stack">${meters}${viewers}${btn('go-modules','Manage modules')}</div></div>`
 if(mode===1)body=`<h3>01　Check audio</h3>${meters}<h3>02　Review the transcript</h3>${log}<div class="between panel"><h3>03　Share with the room</h3>${btn('go-urls','Viewer links →')}</div>${btn('go-modules','Manage modules')}`
 requestAnimationFrame(scrollFeeds)
 return `<div class="${mode===1?'focus':''}">${headingRow}<div class="stack">${sessionControl()}${body}${sessions()}</div></div>`
}
function scrollFeeds(){
 if(following)document.querySelectorAll('[data-stream]').forEach(x=>x.scrollTop=x.scrollHeight)
}
setInterval(()=>{
 if(page!=='health'||!activeFeed())return
 tick++
 captureLine()
 document.querySelectorAll('[data-stream]').forEach(x=>{
  const pos=x.scrollTop
  x.innerHTML=historyText(Number(x.dataset.stream))
  x.scrollTop=following?x.scrollHeight:pos
 })
},4500)
document.addEventListener('change',e=>{
 if(e.target.id==='feedScroll'){following=e.target.checked;scrollFeeds()}
 if(e.target.id==='feedSel'){language=Number(e.target.value);refresh()}
 if(e.target.id==='captionsToggle'){captions=e.target.checked;tick=0;refresh();message(captions?'Captions enabled':'Captions off · Linked modules unchanged')}
})
