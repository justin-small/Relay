{
 const groups=['All',...new Set(all.map(row=>row[2]))]
 const earlier=new Set(Array.from(document.querySelectorAll('a.cover'),link=>new URL(link.href).searchParams.get('page')))
 const featured=all.filter(([id])=>!earlier.has(id))
 const rows=[...featured,...all.filter(row=>!featured.includes(row))]
 let category='All',layout=0,offset=0
 const size=6
 const params=new URLSearchParams(location.search)
 const target=rows.findIndex(([id])=>id===params.get('screen'))
 if(target>=0){
  offset=Math.floor(target/size)*size
  layout=Number(params.get('layout'))
  if(layout===studyLayout(rows[target][0])||![1,3].includes(layout))layout=0
 }
 function renderDesigns(){
  for(const option of $('layouts').children){
   const active=Number(option.dataset.layout)===layout
   option.classList.toggle('on',active)
   option.setAttribute('aria-pressed',String(active))
  }
  const term=$('designSearch').value.trim().toLowerCase()
  const found=rows.filter(row=>(category==='All'||row[2]===category)&&row.slice(0,4).join(' ').toLowerCase().includes(term))
  $('designCount').textContent=found.length+' of '+rows.length+' designs'
  $('designs').replaceChildren()
  for(const [id,title,group] of found.slice(offset,offset+size)){
   const link=document.createElement('a')
   link.className='panel cover'
   const view=layout||studyLayout(id)
   link.href='demo.html?page='+id+'&v='+view
   const image=new Image()
   image.src='collection/previews/'+id+'-'+view+'.jpg'
   image.alt=''
   const label=document.createElement('div')
   label.className='kicker'
   label.textContent=group+' / '+(view===3?'Grid':'Console')
   const name=document.createElement('h3')
   name.textContent=title
   link.append(image,name,label)
   $('designs').append(link)
  }
  if(!found.length)$('designs').textContent='No matching designs. Try another group or search.'
  $('designNav').hidden=found.length<=size
  $('designRange').textContent=(offset+1)+'–'+Math.min(offset+size,found.length)+' of '+found.length
  $('previous').disabled=!offset
  $('next').disabled=offset+size>=found.length
 }
 const groupSelect=$('groupSelect')
 groupSelect.onchange=()=>$('categories').children[groupSelect.selectedIndex].click()
 for(const name of groups){
  groupSelect.add(new Option(name==='All'?'All categories':name,name))
  const button=document.createElement('button')
  button.textContent=name
  button.classList.toggle('on',name===category)
  button.setAttribute('aria-pressed',String(name===category))
  button.onclick=()=>{
   category=name
   groupSelect.value=name
   for(const option of $('categories').children){
    option.classList.toggle('on',option===button)
    option.setAttribute('aria-pressed',String(option===button))
   }
   offset=0
   renderDesigns()
  }
  $('categories').append(button)
 }
 $('layouts').onclick=e=>{
  if(!e.target.dataset.layout)return
  layout=Number(e.target.dataset.layout)
  renderDesigns()
 }
 $('designSearch').oninput=()=>{offset=0;renderDesigns()}
 function turn(step){offset+=step*size;renderDesigns();$('collection').scrollIntoView()}
 $('previous').onclick=()=>turn(-1)
 $('next').onclick=()=>turn(1)
 renderDesigns()
}
