// Preserve the real builder's request and frame interfaces while keeping the rehearsal offline.
const config=broadcastOptions
const forViewers=new URLSearchParams(location.search).get('surface')==='appearance'
if(forViewers)useViewerCopy()
const activeNames=(new URLSearchParams(location.search).get('live')??'Spanish,French').split(',')
config.live=config.targets.filter(t=>activeNames.includes(t.label)).map(t=>t.target)
config.overlays.push({id:'room',name:'Auditorium · Spanish',settings:{preset:'lower',lang:'SPANISH'}})
let number=1
function simulate(path,data,method){
 if(path==='state')return {urls:['http://192.0.2.10:8080']}
 if(!path.startsWith('overlays'))return
 const id=path.split('/')[1]
 if(method==='DELETE')config.overlays=config.overlays.filter(x=>x.id!==id)
 if(method==='POST'||method==='PUT'){
  if(!data.name)throw Error(forViewers?'Enter a design name.':'Enter an overlay name.')
  config.saved=id||'source-'+(++number)
  const item={id:config.saved,name:data.name,settings:data.settings}
  if(id)config.overlays=config.overlays.map(x=>x.id===id?item:x)
  else config.overlays.push(item)
 }
 if(method!=='GET')parent.postMessage({library:{items:config.overlays,number}},'*')
 return config
}
customElements.define('relay-preview',class extends HTMLElement{
 set src(path){
  const query=new URL(path,'https://relay.invalid').searchParams
  this.querySelector('iframe').src='canvas.html?'+query+(forViewers?'#viewer':'')
  query.delete('demo')
  this.design=query.toString()
  if(get('useDesign'))get('useDesign').disabled=false
 }
})
const openPreview=get('ovOpen')
openPreview.onclick=event=>{
 event.preventDefault()
 const url=new URL(openPreview.href)
 const saved=config.overlays.find(x=>url.pathname==='/overlay/'+x.id)
 const q=saved?new URLSearchParams(saved.settings):url.searchParams
 q.set('demo','1')
 window.open('canvas.html?'+q+(forViewers?'#viewer':''),'_blank','noopener')
}
const controls=document.querySelector('.ovb-controls')
const preview=document.querySelector('.ovb-preview')
const fields=[...controls.querySelectorAll('fieldset')]
const sections=document.createElement('nav')
sections.className='categories'
const pickerButtons=fields.map((field,i)=>{
 const b=document.createElement('button')
 b.textContent=field.querySelector('legend').textContent
 b.onclick=()=>choose(i)
 sections.append(b)
 return b
})
function choose(i){
 fields.forEach((field,j)=>{
  field.hidden=i!==j
  pickerButtons[j].setAttribute('aria-pressed',String(i===j))
 })
}
if(variant===2){
 controls.before(sections)
 choose(0)
}else{
 fields[0].before(sections)
 choose(0)
 if(variant===1){
  const next=document.createElement('button')
  next.className='nextStep'
  next.textContent='Next step →'
  next.onclick=()=>{
   const i=fields.findIndex(x=>!x.hidden)
   if(i===4)get('ovName').focus()
   else choose(i+1)
  }
  controls.append(next)
  preview.after(document.querySelector('.ovlink'),document.querySelector('.ovsaved'))
 }
}
preview.after(document.querySelector('.ovsaved'))

// Restore the last applied viewer design through the builder's own input handlers.
function restoreDesign(query){
 const q=new URLSearchParams(query)
 const preset=Array.from(get('ovPresets').children).find(x=>x.dataset.p===q.get('preset'))
 if(!preset)return
 preset.click()
 const values=Object.fromEntries(q)
 if(q.has('w')||q.has('h'))values.res=(values.w||config.defaults.w)+'x'+(values.h||config.defaults.h)
 if(q.has('matte')||q.has('bg'))values.out=values.matte==='1'?'matte':values.bg==='000000'?'black':values.bg==='transparent'?'transparent':'green'
 for(const field of get('ovBuild').querySelectorAll('[data-k]')){
  const key=field.dataset.k
  if(!Object.hasOwn(values,key))continue
  const value=values[key]
  if(field.classList.contains('seg')){
   Array.from(field.children).find(x=>x.dataset.v===value)?.click()
  }else{
   if(field.type==='checkbox')field.checked=value==='1'
   else field.value=field.type==='color'?'#'+value:value
   field.dispatchEvent(new Event('input',{bubbles:true}))
  }
 }
}
if(forViewers){
 document.body.classList.add('viewerDesign')
 document.querySelector('#page-overlay>.title').remove()
 const apply=document.createElement('button')
 apply.id='useDesign'
 apply.className='primary'
 apply.textContent='Apply to viewers'
 apply.disabled=true
 apply.onclick=()=>parent.postMessage({applyDesign:get('ovFrame').design},'*')
 const bar=document.createElement('div')
 bar.className='applyDesign'
 const note=document.createElement('small')
 note.textContent='Apply this design to viewer previews or save it for later.'
 bar.append(note,apply)
 const tabs=document.querySelector('.ovtabs')
 tabs.after(bar)
 tabs.querySelector('[data-ovtab="build"]').textContent='← Back to design'
 tabs.onclick=e=>{
  if(e.target.dataset.ovtab)bar.hidden=e.target.dataset.ovtab==='guides'
 }
 // The native builder batches preview updates. Only apply its most recent completed design.
 let ready
 new MutationObserver(()=>{
  apply.disabled=true
  clearTimeout(ready)
  // Re-selecting an unchanged preset does not reload the frame.
  ready=setTimeout(()=>{apply.disabled=!get('ovFrame').design},300)
 }).observe(get('ovUrl'),{childList:true})
}
if(parent!==window&&new URLSearchParams(location.search).has('surface')){
 window.addEventListener('message',function init(event){
  if(event.source!==parent||!event.data?.initBuilder)return
  window.removeEventListener('message',init)
  if(event.data.library){
   config.overlays=event.data.library.items
   number=event.data.library.number
  }
  if(forViewers&&event.data.design){
   const observer=new MutationObserver(()=>{
    observer.disconnect()
    restoreDesign(event.data.design)
   })
   observer.observe(get('ovPresets'),{childList:true})
  }
  location.hash='overlay'
 })
 window.addEventListener('DOMContentLoaded',()=>parent.postMessage('builderReady','*'))
}
if(forViewers){
 get('ovFont').min=16
 window.addEventListener('message',event=>{
  const size=event.data?.viewerFont
  if(event.source!==parent||!Number.isInteger(size)||size<16||size>160)return
  get('ovFont').value=size
  get('ovFont').dispatchEvent(new Event('input',{bubbles:true}))
 })
}

const recipes=get('ovGuides').querySelector('.ovrecipes')
const guides=[...recipes.children]
studyTabs.inner(recipes,'guide',guides,guides.map(guide=>guide.querySelector('h3').textContent))
