const extra=[
 ['chooser','Caption chooser','The three large choices work well. Use the live language names on each card and preview what Both looks like.'],
 ['translation','Translation','Keep the large captions. Group theme and display controls in a labeled menu to leave more room for language choice.'],
 ['transcription','Transcription','English in the toolbar describes the language while Translation describes the mode. Pair each mode with its language consistently.'],
 ['both','Both languages','The phone stacks two live regions. Their corner labels overlap scrolling words. Give each language a fixed header outside the text area.'],
 ['screen','Kiosk display','Clean typography suits a room screen. Show a short preview of the selected language during setup without persistent controls.'],
 ['present','Presentation','The high contrast and live cursor help tracking. Provide the operator with a safe-area preview of the top and bottom lines.'],
 ['overlay','Overlay output','The lower third stays out of the picture. Verify line wrapping with long translated phrases on a busy background.'],
 ['status','Status display','Stopped breaks across lines on desktop. Size status words to the narrowest tile or switch to two columns earlier. The phone stack reads well.'],
 ['tally','Camera tally','The unconfigured screen asks for a URL parameter. Offer a camera picker or generate its link from camera setup.'],
 ['alert','Alert sender','The sender name is prominent. After saving, emphasize the recipient and delivery feedback.'],
 ['home','Signed-in home','The compact tool list is easy to scan. Carry these task names into operator search.'],
 ['login','Sign in','The narrow form gives sign-in a clear focus. Add a way back to the viewer for visitors who land here by mistake.'],
 ['crew','Crew home','Nine bottom destinations compete at phone width and the last label reaches the edge. Keep Home, Chat, Checklist and the active assignment visible. Put remaining tools under More.'],
 ['crew-activity','Activity','The filter controls dominate the empty feed. Collapse default filters into a single summary.'],
 ['crew-chat','Chat','Channel selection and composer are distant from the bottom bar. Anchor the composer above navigation and label the destination.'],
 ['crew-checklists','Checklist','No plan leaves an almost empty page. Explain when the next checklist will appear.'],
 ['crew-intercom','Talk','Talk and Talkback are neighbors with similar names. Label this by audience, such as Team intercom.'],
 ['crew-nosound','No sound','Keep the single check action. Surface the same diagnosis from Audio input and Session health.'],
 ['crew-pcchart','Chart','A blank chart area needs a specific missing-plan or missing-song state and a link to today’s plan.'],
 ['crew-ppslides','Slides','The dark preview can look live while disconnected. Overlay an explicit waiting state on the preview.'],
 ['crew-resources','Files','Separate finding a file from uploading one. Keep the list prominent before the creation form.'],
 ['crew-talkback','Talkback','Show the recipient and microphone state before the talk action. Distinguish this channel from group intercom.']
].map(([id,title,note])=>['_'+id,title,id.startsWith('crew')?'Crew phone':'Standalone',note])
const all=pages.concat(extra)
const $=id=>document.getElementById(id)
let selected,width=1440
function filterPages(){
 const matches=all.filter(x=>x.slice(1,4).join(' ').toLowerCase().includes($('search').value.toLowerCase()))
 let group=''
 $('list').innerHTML=matches.map(([id,name,g])=>{
 const label=group===g?'':'<div class="kicker" style="margin-top:16px">'+g+'</div>'
 group=g
 return label+'<button class="'+(selected===id?'on':'')+'" data-id="'+id+'">'+name+'</button>'
 }).join('')||'<p>No matching screens</p>'
}
function display(jump=false){
 const [id,name,g,note,...heights]=all.find(x=>x[0]===location.hash.slice(1))||pages[0]
 selected=id
 const sizes=heights.length?[1440,1024,390]:[1440,390]
 if(!sizes.includes(width))width=1440
 const file='screens/'+id+'-'+width+'.jpg'
 $('detail').innerHTML=`<div class="between"><h2>${name}</h2>${['health','urls','modules','users','network','ppcontrol','targets','blocklist','overlay','recordings','appearance','audit','screens','schedules','automation'].includes(id)?'<a href="demo.html?page='+id+'">Try 3 mockups ↗</a>':''}</div>
 <p>${note}</p><div class="between" style="margin-bottom:16px"><div class="bar">${sizes.map(w=>'<button class="'+(w===width?'on':'')+'" data-width="'+w+'">'+w+' px</button>').join('')}</div>
 <small>${heights.length?'Panel height · '+heights[sizes.indexOf(width)].toLocaleString('en-US')+' px':g}</small></div>
 <a href="${file}" target="_blank" rel="noopener"><img id="shot" style="max-width:${width}px" src="${file}" alt="${name} at ${width} pixels"></a>`
 filterPages()
 if(jump){$('browse').scrollIntoView();const b=$('list').querySelector('.on');if(b)$('list').scrollTop=b.offsetTop-$('list').querySelector('button').offsetTop-40}
}
$('search').oninput=filterPages
$('browse').onclick=e=>{
 const {id,width:w}=e.target.dataset
 if(id){if(location.hash==='#'+id)display(true);else location.hash=id}
 if(w){width=Number(w);display()}
}
window.onhashchange=()=>display(true)
display(Boolean(location.hash))
