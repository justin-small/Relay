// Shared by operator studies, network drill-downs and setup guides.
const studyTabs=(()=>{
 // Leave each form in its original DOM position. Relay still owns the hidden
 // attribute for conditional sections, including permission and device states.
 function attach({page,id,buttons,sections,groups,grid=false,extra=null,extraTabs=[]}){
  const sets=Object.entries(groups).map(([label,positions],i)=>{
   const panes=positions.map(pos=>sections[pos])
   const button=document.createElement('button')
   button.className='sectionChoice'
   button.textContent=label
   button.id='task-'+id+'-'+i
   button.type='button'
   button.setAttribute('role','tab')
   for(const [n,pane] of panes.entries()){
    if(!pane.id)pane.id=button.id+'-pane-'+n
    pane.setAttribute('aria-labelledby',button.id)
    if(pane.tagName!=='DETAILS')pane.setAttribute('role','tabpanel')
    pane.classList.add('taskPane')
   }
   button.setAttribute('aria-controls',panes.map(pane=>pane.id).join(' '))
   buttons.append(button)
   return {button,panes}
  })
  let selected=0
  function activate(i,expand=true){
   selected=i
   for(const [j,{button,panes}] of sets.entries()){
    const active=i===j
    button.setAttribute('aria-selected',String(active))
    button.tabIndex=active?0:-1
    for(const pane of panes){
     pane.toggleAttribute('data-parked',!active)
     if(active&&expand&&pane.tagName==='DETAILS')pane.open=true
    }
   }
   if(extra)extra.toggleAttribute('data-parked',!extraTabs.includes(i))
   const visible=sets[i].panes.filter(pane=>!pane.hidden)
   page.classList.toggle('paired',grid&&visible.length===2)
   visible.forEach((pane,n)=>pane.classList.toggle('leftTask',grid&&visible.length===2&&n===0))
  }
  function sync(){
   for(const {button,panes} of sets)button.hidden=panes.every(pane=>pane.hidden)
   const i=sets[selected].button.hidden?sets.findIndex(set=>!set.button.hidden):selected
   buttons.hidden=sets.filter(set=>!set.button.hidden).length<2
   if(i>=0)activate(i,false)
  }
  const observer=new MutationObserver(sync)
  for(const [i,{button,panes}] of sets.entries()){
   for(const pane of panes)observer.observe(pane,{attributes:true,attributeFilter:['hidden']})
   button.onclick=()=>activate(i)
   button.onkeydown=e=>{
    const enabled=sets.map(set=>set.button).filter(b=>!b.hidden)
    const pos=enabled.indexOf(button),count=enabled.length
    const next={ArrowRight:(pos+1)%count,ArrowLeft:(pos+count-1)%count,Home:0,End:count-1}
    if(!Object.hasOwn(next,e.key))return
    e.preventDefault()
    enabled[next[e.key]].click()
    enabled[next[e.key]].focus()
   }
  }
  sync()
  return target=>{
   const i=sets.findIndex(({panes})=>panes.some(pane=>pane.contains(target)))
   if(i>=0)activate(i)
   else if(extra?.contains(target))activate(extraTabs[0])
  }
 }

 function inner(page,id,sections,labels){
  if(!page||sections.length!==labels.length)return
  const buttons=document.createElement('div')
  buttons.className='sectionTabs subTasks'
  buttons.setAttribute('role','tablist')
  buttons.setAttribute('aria-label','View')
  const groups=Object.fromEntries(labels.map((name,i)=>[name,[i]]))
  sections[0].before(buttons)
  const reveal=attach({page,id,buttons,sections,groups})
  for(const pane of sections){
   pane.addEventListener('study-reveal',e=>reveal(e.target))
   pane.addEventListener('invalid',e=>reveal(e.target),true)
  }
 }
 return {attach,inner}
})()
