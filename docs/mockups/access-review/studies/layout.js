function node(tag,label,cls){
 const el=document.createElement(tag)
 el.textContent=label;el.className=cls||''
 return el
}
function control(label,fn){
 const button=node('button',label)
 button.onclick=fn
 return button
}
function drawModels(){
 for(const svg of document.querySelectorAll('#nmClosets svg:not(.hardware)')){
  const box=svg.parentElement
  const model=box.querySelector('.cap').textContent.split(' · ')[0]
  const device=[gateway,booth,ap].find(d=>d.model===model)
  if(!device)continue
  const img=document.createElementNS(svg.namespaceURI,'image')
  img.setAttribute('href',device.model+'.svg')
  const size=device===ap?220:1000,height=device===ap?220:110
  img.setAttribute('width',size);img.setAttribute('height',height)
  svg.setAttribute('viewBox',`0 0 ${size} ${height}`)
  svg.classList.add('hardware')
  svg.style.maxWidth=''
  const groups=[...svg.querySelectorAll('.nmport')]
  svg.replaceChildren(img,...groups)
  if(device===ap)svg.classList.add('disc')
  groups.forEach((g,i)=>{
   const isSwitch=device===booth
   const x=isSwitch?(i>=24?901:322+Math.floor(i/2)*46+Math.floor(i/8)*8):(i>=9?897:i===8?819:601+Math.floor(i/2)*44)
   const y=!isSwitch&&i===8?39:isSwitch||i<8?(i%2?56:23):(i===9?23:56)
   g.setAttribute('transform',`translate(${x} ${y})`)
   const hit=g.querySelector('.jack')
   for(const [key,value] of Object.entries({x:0,y:0,width:35,height:30}))hit.setAttribute(key,value)
   for(const dot of g.querySelectorAll('circle')){
    dot.setAttribute('cx',dot.classList.contains('led')?5:30)
    dot.setAttribute('cy',24);dot.setAttribute('r',3.4)
   }
   g.querySelector('text').remove();g.querySelector('.tab').remove()
  })
  const face=node('div','','face')
  box.insertBefore(face,svg);face.append(svg)
  const title=node('div',device.name,'deviceTitle')
  title.append(node('small',device.model+'  ·  '+device.ips[0]))
  box.querySelector('.cap').replaceWith(title)
  if(device!==ap){
   const zoom=control('Zoom',ev=>{
    ev.stopPropagation()
    zoom.textContent=face.classList.toggle('zoomed')?'Fit':'Zoom'
    face.scrollLeft=face.scrollWidth
   })
   title.append(zoom)
   if(innerWidth<680)face.scrollLeft=face.scrollWidth
  }
 }
}
function networkLayout(){
 const rack=get('nmClosets')
 new MutationObserver(drawModels).observe(rack,{childList:true,subtree:true})
 drawModels()
 const tabs=get('nmTabs')
 const groups=[['Equipment','racks','map','ports','find'],['Service','checks','watch','print','computer'],['UniFi','unifi','unifi_wifi','unifi_av','unifi_console']]
 for(const [title,...ids] of groups){
  const group=node('div','','tabGroup')
  group.append(node('strong',title))
  for(const id of ids)group.append(tabs.querySelector(`[data-tab="${id}"]`))
  tabs.append(group)
 }
 const bar=node('div','','shortcuts')
 const choose=id=>tabs.querySelector(`[data-tab="${id}"]`).click()
 bar.append(control('Pre-service check',()=>choose('checks')),control('Ports & notes',()=>choose('ports')))
 get('nmSum').after(bar)
 if(variant===1){
  const menu=control('All 12 views ▾',()=>tabs.classList.toggle('expanded'))
  bar.prepend(menu)
  tabs.addEventListener('click',()=>tabs.classList.remove('expanded'))
  const select=document.createElement('select')
  select.setAttribute('aria-label','Current network view')
  for(const t of tabs.querySelectorAll('button'))select.add(new Option(t.textContent,t.dataset.tab))
  select.onchange=()=>choose(select.value)
  bar.prepend(select)
  new MutationObserver(()=>select.value=tabs.querySelector('[aria-selected=true]').dataset.tab).observe(tabs,{attributes:true,attributeFilter:['aria-selected'],subtree:true})
 }
 if(variant===2){
  const tiles=node('div','','tiles')
  for(const [label,text,id] of [['Connected','3 UniFi devices','racks'],['Traffic','NDI & Dante','unifi_av'],['Camera 2','100 Mbps · Check','ports'],['Internet','9 ms · Online','unifi']]){
   const b=control(label,()=>choose(id))
   b.append(node('strong',text));tiles.append(b)
  }
  tabs.before(tiles)
 }
 get('page-network').dispatchEvent(new CustomEvent('relay:tab',{detail:'racks'}))
 get('page-network').addEventListener('click',e=>{
  if(e.target.closest('.nmport,.nmunit,#nmIssues button')&&(innerWidth<981||get('nmDrawer').getBoundingClientRect().top<0))get('nmDrawer').scrollIntoView({block:'start'})
 })
 document.querySelectorAll('a[download]').forEach(a=>{
  a.addEventListener('click',()=>{
   const which=a.getAttribute('href').split('/').pop()
   const rows=which==='patch.csv'?[['Device','Port','Connected to'],...documents().patch.flatMap(d=>d.ports.map(p=>[d.device,p.port,p.to.map(t=>t.device).join(' ')]))]:
    [['Cable','From','To','Note'],...cables.flatMap(c=>{
     const line=(x,y)=>[c.id,x.gear+' '+x.shown,y.gear+' '+y.shown,c.note]
     return which==='labels.csv'?[line(c.a,c.b),line(c.b,c.a)]:[line(c.a,c.b)]
    })]
   const csv=rows.map(row=>row.map(x=>'"'+String(x??'').replace(/^[=+@-]/,"'$&").replaceAll('"','""')+'"').join(',')).join('\r\n')
   const url=URL.createObjectURL(new Blob([csv],{type:'text/csv'}))
   a.href=url;a.download=which
   setTimeout(()=>{URL.revokeObjectURL(url);a.setAttribute('href','/api/admin/network/docs/'+which)},1000)
  })
 })
 document.addEventListener('click',e=>{
  const link=e.target.closest('a')
  if(!link)return
  if(link.href.startsWith('http://192.0.2.')){e.preventDefault();feedback('Sample address · No physical device')}
  if(link.hash&&link.getAttribute('href').startsWith('#')){
   e.preventDefault()
   if(link.hash==='#network/ports')choose('ports')
   else parent.postMessage({page:link.hash.slice(1)},'*')
  }
 })
}
function presentationLayout(){
 const root=get('page-ppcontrol')
 const left=root.querySelector('.ppcols>div')
 const [live,slides]=left.querySelectorAll(':scope > section')
 live.classList.add('present');slides.classList.add('thumbnails')
 const help=document.createElement('details')
 help.append(node('summary','Keyboard & access'),root.querySelector('.sub'))
 root.querySelector('h2').append(help)
 const mode=control('View only',()=>{
  state.view_only=!state.view_only
  mode.textContent=state.view_only?'Enable controls':'View only'
  document.body.classList.toggle('readonly',state.view_only)
  if(state.view_only&&get('pcTabEdit').hidden===false)get('pcTabs').querySelector('button').click()
  window.dispatchEvent(new Event('hashchange'))
 })
 root.querySelector('h2').append(mode)
 const tabs=root.querySelector('.pptabs')
 if(variant===1){
  const tools=node('div','','taskbar')
  const choose=(view)=>{
   slides.hidden=view!==0;tabs.hidden=view!==1
   ;[...tools.children].forEach((b,i)=>b.classList.toggle('primary',i===view))
  }
  tools.append(control('Slide grid',()=>choose(0)),control('Show controls · 8 tabs',()=>choose(1)))
  live.after(tools);left.append(tabs);choose(1)
 }
 if(variant===2){
  root.querySelector(".ppcols").append(slides)
  left.append(tabs)
  live.querySelector(".ppbar").before(get("pcNow"))
 }
 const dock=get('ppDock')
 dock.setAttribute('aria-label','Clear individual layers')
 document.addEventListener('click',e=>{
  if(e.target.closest('a[href="#modules"]')){e.preventDefault();parent.postMessage({page:'modules'},'*')}
 })
}
if(get('nmClosets'))networkLayout()
else presentationLayout()

// Keep live state, history and setup separate without reloading the network.
if(get('nmTabs')){
 const groups=[
  ['ports',[':scope>section:first-child','#nmCables','#nmTrace','#nmChannels'],['Device ports','Cables','Signal path','Channels']],
  ['unifi',['#ufLive','#ufHist','#ufSpeedSect'],['Overview','Internet history','Speed tests']],
  ['unifi_wifi',['#ufWifiSect','#ufClientsSect','#ufEventsSect'],['Access points','Clients','Joins & leaves']],
  ['unifi_console',['#ufGearSect','#ufChangesSect','#ufSettings'],['Network gear','Changes','Console settings']]
 ]
 for(const [key,selectors,labels] of groups){
  const pane=document.querySelector('.nmpane[data-pane="'+key+'"]')
  const sections=selectors.map(selector=>pane.querySelector(selector))
  studyTabs.inner(pane,'network-'+key,sections,labels)
 }
}
