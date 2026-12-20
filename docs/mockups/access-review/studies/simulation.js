// The shipped UI runs in this frame. Only the in-memory transport below supplies data.
const get=id=>document.getElementById(id)
const variant=Number(new URLSearchParams(location.search).get('mode'))===2?2:0
document.body.className=['console','focus','grid'][variant]
window.relayCan=()=>true
let timeout
function feedback(text){
 const out=get('feedback')
 out.textContent=text;out.hidden=false
 clearTimeout(timeout);timeout=setTimeout(()=>out.hidden=true,1900)
}
window.fetch=async (url,opts={})=>{
 const u=new URL(url,'https://relay.invalid')
 const method=opts.method||'GET'
 const payload=opts.body?JSON.parse(opts.body):{}
 const data=await simulate(u.pathname.replace(/^\/api\/admin\//,''),payload,method,u.searchParams)
 if(data===undefined){
  console.warn('Unsupported simulation',method,u.pathname)
  return Response.json({error:'Unavailable in this rehearsal.'},{status:404})
 }
 if(method!=='GET')feedback(data.feedback||'Updated in rehearsal')
 return Response.json(data)
}
document.addEventListener('keydown',e=>{
 if(e.target.matches('input,textarea,select,[contenteditable]'))return
 if(/^[12]$/.test(e.key))parent.postMessage(Number(e.key),'*')
 if((e.ctrlKey||e.metaKey)&&e.key==='k'){e.preventDefault();parent.postMessage('directory','*')}
})
window.RelayAdmin={$:get}
