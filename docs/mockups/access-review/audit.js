const $=id=>document.getElementById(id)
let selected,width=1440,start=0
const batchSize=8
function filterPages(){
 const matches=all.filter(x=>x.slice(1,4).join(' ').toLowerCase().includes($('search').value.toLowerCase()))
 let group=''
 const controls=matches.length<=batchSize?'':`<div class="between"><button data-step="-1" ${start===0?'disabled':''}>Previous</button><small>${start+1}–${Math.min(start+batchSize,matches.length)} of ${matches.length}</small><button data-step="1" ${start+batchSize>=matches.length?'disabled':''}>Next</button></div>`
 $('list').innerHTML=controls+matches.slice(start,start+batchSize).map(([id,name,g])=>{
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
 $('detail').innerHTML=`<div class="between"><h2>${name}</h2><a href="demo.html?page=${id}">Compare 2 layouts ↗</a></div>
 <p>${note}</p><div class="between" style="margin-bottom:16px"><div class="bar">${sizes.map(w=>'<button class="'+(w===width?'on':'')+'" data-width="'+w+'">'+w+' px</button>').join('')}</div>
 <small>${heights.length?'Panel height · '+heights[sizes.indexOf(width)].toLocaleString('en-US')+' px':g}</small></div>
 <a href="${file}" target="_blank" rel="noopener"><img id="shot" style="max-width:${width}px" src="${file}" alt="${name} at ${width} pixels"></a>`
 if(!$('search').value)start=Math.floor(all.findIndex(row=>row[0]===id)/batchSize)*batchSize
 filterPages()
 if(jump)$(innerWidth<=780?'detail':'browse').scrollIntoView()
}
$('search').oninput=()=>{start=0;filterPages()}
$('browse').onclick=e=>{
 const {id,width:w,step}=e.target.dataset
 if(step){start+=Number(step)*batchSize;filterPages()}
 if(id){if(location.hash==='#'+id)display(true);else location.hash=id}
 if(w){width=Number(w);display()}
}
function openAuditEntry(){
 const known=all.some(([id])=>location.hash==='#'+id)
 if(known||!selected)display(known)
}
window.onhashchange=openAuditEntry
openAuditEntry()
