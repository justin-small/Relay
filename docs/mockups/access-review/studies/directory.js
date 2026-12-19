// Standalone rehearsal data for the shipping Users interface. No supplied passwords are stored.
const {el}=relayUI
const now=()=>new Date().toISOString()
let serial=20
const users=['Alex Morgan','Jamie Chen','Elena Ruiz','Grace Lee','Micah Brooks','Sam Rivera'].map((name,i)=>({
 id:i+1,name,username:name.split(' ')[0].toLowerCase(),role:['owner','operator','admin','viewer','member','operator'][i],
 pin_set:i<3,disabled:i===5,last_login:new Date(Date.now()-360000*(i+1)).toISOString()
}))
const phones=['Booth iPad','Jamie’s phone','Jamie’s phone · Crew','Lobby iPad'].map((name,i)=>({
 id:i+1,name,user_id:[1,2,2,4][i],last_seen:now(),parts:[{label:['PIN','Intercom','Crew','Check-in'][i],detail:['Signed in']}]
}))
const trusted={devices:[{id:1,name:'Booth iPad',created_by:'Alex Morgan',created:now(),last_used:now()}],this:null}
const tokens=['Stage timer','Companion'].map((name,i)=>({id:i+1,name,user_id:i+2,hint:'demo'+i,last_used:now()}))
window.RELAY_ME={user:users[0],device:{trusted:false}}
window.RelayShell={sortRows:(rows,key,dir)=>rows.sort((x,y)=>dir*String(x[key]||'').localeCompare(String(y[key]||'')))}
const byId=(arr,id)=>arr.find(x=>x.id===Number(id))
const remove=(arr,x)=>{if(x)arr.splice(arr.indexOf(x),1)}
function removeFor(arr,id){for(const item of [...arr])if(item.user_id===id)remove(arr,item)}
function directory(path,{method='GET',body}={}){
 const p=body?JSON.parse(body):{}
 const [key,id,action]=path.slice('/api/admin/'.length).split('/')
 if(key==='users'){
  const u=byId(users,id)
  if(method==='GET')return {...reference,users}
  if(!id){
   if(!/^[a-z0-9._-]{3,32}$/i.test(p.username)||!p.name)throw Error('Enter a name and a valid username.')
   if(users.some(x=>x.username.toLowerCase()===p.username.toLowerCase()))throw Error('That username is already in use.')
   const user={name:p.name,username:p.username,role:p.role,id:++serial,must_change_password:true,disabled:false,pin_set:false}
   users.push(user)
   return {user}
  }
  if(action==='password')u.must_change_password=true
  if(action==='signout'||p.disabled||action==='password')u.signedOut=true
  if(method==='DELETE'){removeFor(tokens,u.id);removeFor(phones,u.id);remove(users,u)}
  if(method==='PUT'){
   if(p.name==='')throw Error('Enter a name.')
   Object.assign(u,p)
   if(p.disabled)removeFor(tokens,u.id)
  }
  return {user:u}
 }
 if(key==='phones'){
  const phone=byId(phones,id)
  if(method==='DELETE')remove(phones,phone)
  if(method==='PUT'&&p.name)phone.name=p.name
  if(action==='merge'){byId(phones,p.into).parts.push(...phone.parts);remove(phones,phone)}
  return {phones:phones.map(x=>({...x,user:byId(users,x.user_id).name}))}
 }
 if(key==='tokens'){
  if(method==='DELETE')remove(tokens,byId(tokens,id))
  return {tokens:tokens.map(t=>({...t,user_name:byId(users,t.user_id).name,username:byId(users,t.user_id).username}))}
 }
 if(key==='trusted-devices'){
  if(method==='POST'){
   let device=byId(trusted.devices,trusted.this)
   if(!device){
    device={id:++serial,created:now(),created_by:users[0].name}
    trusted.devices.push(device);trusted.this=device.id
   }
   device.name=p.name;device.last_used=now()
   return {device}
  }
  if(method==='DELETE'){
   remove(trusted.devices,byId(trusted.devices,id))
   if(trusted.this===Number(id))trusted.this=null
  }
  return trusted
 }
 throw Error('Unavailable in rehearsal.')
}
Object.assign(window.RelayAdmin,{el,api:async (...args)=>structuredClone(directory(...args)),okMsg:feedback,alertMsg:feedback})
const root=get('page-users')
const areas=[...root.querySelectorAll('section')]
const tabs=el('div','tabs')
const editor=el('div','accountEditor')
const add=get('userAdd')
const list=get('userList')
const people=areas[0]
const roles=areas.at(-1)
const title=root.querySelector('.title')
const links=el('div','related')
const roster=el('div','directory')
const hint=el('div','note','Use sample data only. Changes stay in this rehearsal.')
root.querySelector('.sub').replaceWith(tabs)
title.append(add)
people.before(roster)
roster.append(people,editor)
editor.append(get('userSecret'),get('userPanel'),links,hint)
editor.prepend(el('h3','','Account details'))
people.classList.add('people')
const names=['People','Phones','Trusted devices','API tokens','Role permissions']
function selectTab(i){
 const overview=variant===2&&i===0
 roster.hidden=i!==0
 areas.forEach((area,n)=>area.hidden=i!==n&&!(overview&&area===roles))
 tabs.querySelectorAll('button').forEach((b,j)=>b.setAttribute('aria-selected',String(i===j)))
}
names.forEach((label,i)=>{
 const b=el('button','',label)
 b.onclick=()=>selectTab(i)
 tabs.append(b)
})
add.addEventListener('click',()=>selectTab(0))
get('userPanel').addEventListener('click',e=>{if(e.target.textContent==='Cancel')links.replaceChildren()})
function related(row){
 const u=users.find(x=>x.username===row.cells[1].textContent)
 if(!u)return
 links.replaceChildren()
 list.querySelectorAll('tr').forEach(r=>r.classList.toggle('chosen',r===row))
 for(const [label,items,i] of [['Phones',phones,1],['API tokens',tokens,3]]){
  const own=items.filter(x=>x.user_id===u.id)
  const b=el('button','',label+' · '+(own.map(x=>x.name).join(', ')||'None')+' →')
  b.onclick=()=>selectTab(i)
  links.append(b)
 }
 if(u.signedOut)links.append(el('small','','Signed out of all sessions'))
}
list.addEventListener('click',e=>{
 const row=e.target.closest('tr')
 if(!row?.querySelector('button'))return
 if(!e.target.closest('button')){row.querySelector('button').click();return}
 related(row)
})
let initial=true
new MutationObserver(()=>{
 for(const row of list.rows){
  if(row.cells.length<2)continue
  const name=row.cells[0].querySelector('strong').textContent
  row.cells[0].dataset.initials=name.split(' ').map(x=>x.charAt(0)).join('').slice(0,2)
 }
 if(initial&&list.querySelector('button')){
  initial=false
  if(variant===0&&innerWidth>780)list.querySelector('[aria-label="Edit Jamie Chen"]')?.click()
 }
}).observe(list,{childList:true})
function syncEditor(){
 const opened=!get('userPanel').hidden||!get('userSecret').hidden
 editor.classList.toggle('empty',!opened)
 if(get('userPanel').hidden||get('newUserName'))links.replaceChildren()
 if(opened&&(variant!==0||innerWidth<=780))editor.scrollIntoView({block:'nearest'})
}
new MutationObserver(syncEditor).observe(editor,{subtree:true,attributes:true,attributeFilter:['hidden']})
syncEditor()
const search=el('input')
search.type='search';search.placeholder='Find a permission or group…'
search.setAttribute('aria-label','Filter permissions')
roles.querySelector('h3').after(search)
function filterRoles(){
 const q=search.value.trim().toLowerCase()
 let group=null
 for(const row of get('roleRef').querySelectorAll('tbody tr')){
  if(row.classList.contains('grp')){group=row;group.hidden=true;continue}
  row.hidden=!(group.textContent+' '+row.cells[0].textContent).toLowerCase().includes(q)
  if(!row.hidden)group.hidden=false
 }
}
search.oninput=filterRoles
new MutationObserver(filterRoles).observe(get('roleRef'),{childList:true})
selectTab(0)
