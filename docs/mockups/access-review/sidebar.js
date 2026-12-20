if(new URLSearchParams(location.search).get('sidebar')==='1'){
 const pathsByName={
  'Session health':'M2 12h4l3-8 5 16 3-8h5',
  'Viewer links':'M10 13a5 5 0 0 0 7 0l4-4a5 5 0 0 0-7-7l-2 2M14 11a5 5 0 0 0-7 0l-4 4a5 5 0 0 0 7 7l2-2',
  Screens:'M3 4h18v13H3zM8 21h8M12 17v4',
  Schedules:'M3 5h18v16H3zM7 3v4m10-4v4M3 10h18M7 14h2m3 0h2m-7 3h2',
  Automation:'M13 2 4 14h7l-1 8 10-13h-8z',
  Captions:'M2 5h20v14H2zM10 10a3 3 0 1 0 0 4M18 10a3 3 0 1 0 0 4',
  Output:'M9 4H3v16h6m-2-8h14m-5-5 5 5-5 5',
  Show:'M3 3h18v14H3zM10 7l5 3-5 3zM8 21h8',
  People:'M15 21v-2a6 5 0 0 0-12 0v2M13 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0M17 4q6 3 0 6m0 5q5 1 4 6',
  Video:'M2 6h13v12H2zM15 10l7-4v12l-7-4',
  Sound:'M3 10v4m5-9v14m5-17v20m5-15v10m4-7v4',
  Building:'M5 21V3h14v18M2 21h20M9 7h1m4 0h1m-6 4h1m4 0h1m-5 10v-5h4v5',
  System:'M3 7h4m4 0h10M3 17h10m4 0h4M7 5h4v4H7zM13 15h4v4h-4z',
  Previews:'M2 12q10-16 20 0-10 16-20 0M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  search:'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0m-2 5 6 6',
  next:'M9 6l6 6-6 6',back:'M15 6l-6 6 6 6',
  panel:'M2 4h20v16H2zM9 4v16'
 }
 function glyph(name){
  const svg=document.createElementNS('http://www.w3.org/2000/svg','svg')
  svg.setAttribute('viewBox','0 0 24 24')
  svg.setAttribute('aria-hidden','true')
  const path=document.createElementNS(svg.namespaceURI,'path')
  path.setAttribute('d',pathsByName[name])
  svg.append(path)
  return svg
 }
 const header=document.querySelector('header')
 const rail=document.createElement('nav')
 rail.id='sideRail'
 rail.setAttribute('aria-label','Main navigation')
 const drawer=document.createElement('dialog')
 drawer.id='navDrawer'
 drawer.setAttribute('aria-label','Navigation')
 const narrow=matchMedia('(max-width:1150px)')
 const shortcuts=['health','urls','screens','schedules','automation']
 const categories=[...new Set(all.map(row=>row[2]))]
 const groups=categories.filter(name=>!['Standalone','Crew phone'].includes(name))
 const trailLabel=document.createElement('span')
 trailLabel.id='sidePath'
 const list=document.createElement('div')
 list.id='sideList'
 function control(label,icon,handler){
  const button=document.createElement('button')
  button.type='button'
  if(icon)button.append(glyph(icon))
  button.append(label)
  button.onclick=handler
  return button
 }
 const open=control('','panel',()=>{
  if(narrow.matches)drawer.showModal()
  else document.body.classList.remove('railHidden')
  collapse.focus()
 })
 open.setAttribute('aria-label','Open navigation')
 open.setAttribute('aria-controls',rail.id)
 function hide(){
  if(drawer.open)drawer.close()
  else document.body.classList.add('railHidden')
  open.focus()
 }
 const collapse=control('','panel',hide)
 collapse.setAttribute('aria-label','Close navigation')
 const brandRow=document.createElement('div')
 brandRow.className='sideBrand'
 brandRow.append(header.querySelector('.brand'),collapse)
 const search=control('Find a page','search',()=>{drawer.close();jump()})
 search.id='sideSearch'
 const key=document.createElement('kbd')
 key.textContent=/Mac/.test(navigator.platform)?'⌘ K':'Ctrl K'
 search.append(key)
 rail.append(brandRow,search,list)
 document.body.classList.add('withRail')
 document.body.append(drawer)
 header.prepend(open,trailLabel)

 let group=''
 function label(text){
  const heading=document.createElement('h2')
  heading.textContent=text
  list.append(heading)
 }
 function link(id){
  const button=control(screens[id],!group&&shortcuts.includes(id)?screens[id]:null,()=>{
   drawer.close()
   if(id!==page)go(id)
  })
  button.dataset.dest=id
  list.append(button)
 }
 function category(name){
  const button=control(name==='Show'?'Show control':name,pathsByName[name]?name:'Previews',()=>{
   group=name
   draw()
   list.querySelector('button').focus()
  })
  button.append(glyph('next'))
  button.dataset.group=name
  list.append(button)
 }
 function draw(){
  list.replaceChildren()
  if(group){
   const parent=['Standalone','Crew phone'].includes(group)?'Previews':''
   list.append(control(parent||'All sections','back',()=>{
    const previous=group
    group=parent
    draw()
    list.querySelector('[data-group="'+previous+'"]').focus()
   }))
   label(group==='Show'?'Show control':group)
   if(group==='Previews')['Standalone','Crew phone'].forEach(category)
   else for(const [id,,name] of all)if(name===group)link(id)
  }else{
   label('Quick access')
   shortcuts.forEach(link)
   label('Browse')
   groups.forEach(category)
   category('Previews')
  }
  window.syncSidebar()
 }
 window.syncSidebar=()=>{
  const section=all.find(([id])=>id===page)[2]
  trailLabel.textContent=section+'  /  '+screens[page]
  const currentLink=list.querySelector('[data-dest="'+page+'"]')
  for(const item of list.children){
   item.removeAttribute('aria-current')
   if(item===currentLink)item.setAttribute('aria-current','page')
   else if(!currentLink&&item.dataset.group===(groups.includes(section)||group?section:'Previews'))item.setAttribute('aria-current','location')
  }
 }
 function position(){
  drawer.close()
  if(narrow.matches)drawer.append(rail)
  else document.body.prepend(rail)
 }
 narrow.addEventListener('change',position)
 drawer.addEventListener('click',e=>{if(e.target===drawer)drawer.close()})
 rail.addEventListener('keydown',e=>{
  if(e.key==='Escape'&&group){e.preventDefault();list.querySelector('button').click()}
  if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k')drawer.close()
  if(!e.ctrlKey&&!e.metaKey)e.stopPropagation()
 })
 position()
 draw()
}
