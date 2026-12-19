const origins=['http://192.0.2.10:8080','https://watch.example.org','http://192.0.2.11:8080']
const networks=['Venue Wi-Fi','Remote audience','Wired LAN']
const panelURLs=['https://192.0.2.10:8443/admin','https://192.0.2.11:8443/admin']
const fingerprint='27:42:B5:1D:0C:92:6A:E2:71:66:A1:A4:53:5D:EC:F6:6E:C8:74:05:B7:8E:22:7F:0B:7C:55:69:09:33:40:98'
let kiosk=0
const isoCodes=['es','pt','fr','de','it','ru','zh','ja','ko','hi','id','vi','ar','ne','te','hmn']
function link(i){
 const u=new URL('/'+paths[i],origins[network])
 if(i===4&&kiosk){
  u.searchParams.set('stream',kiosk===1?'transcription':'translation')
  if(kiosk!==1)u.searchParams.set('lang',isoCodes[languages.indexOf(translations[kiosk-1])])
 }
 return u.href
}
function preview(i){
 const selectedFeed=firstTranslation()
 const index=kiosk?kiosk-1:selectedFeed
 const output=n=>n<0?'<p>No translations enabled.</p>':transcript(n)
 const body=i===5?`<div class="overlayPreview"><span>${activeFeed()?spoken[Math.max(0,selectedFeed)][(tick+2)%8]:feedState()}</span></div>`:i===3?choices('preview',feeds.slice(0,3),-1):i===2?transcript(0)+output(selectedFeed):output(i===1?0:i===4?index:selectedFeed)
 show(feeds[i],`<p>${networks[network]} · Simulated output</p><div class="stack">${body}<code>${link(i)}</code>${btn('copy'+i,'Copy link')}</div>`)
 if(viewerDesign&&activeFeed()&&[0,1,2,4].includes(i)){
  const lang=i===1?0:i===4?index:selectedFeed
  if(lang>=0){
   const canvas=document.createElement('iframe')
   canvas.className='viewerCanvas'
   canvas.title='Applied viewer design'
   canvas.src=viewerCanvas(i===2?'both':lang?'translation':'transcription',translations[lang].toUpperCase())
   modal.querySelector('.stack').prepend(canvas)
  }
 }
 scrollFeeds()
}
function destinations(){
 return `<section class="panel stack"><h3>All addresses · ${feeds[destination]}</h3>${origins.map((_,j)=>btn('net'+j,`${networks[j]}<small>${new URL(link(destination).slice(origins[network].length),origins[j]).href}</small>`,j===network?'on pick':'pick')).join('')}</section>`
}
function settingsFor(i){
 if(i===4)return `<label>Room display feed<select id="screenMode">${['Automatic · First live language','English source',...translations.slice(1).map(x=>x+' translation')].map((s,j)=>j>1&&!enabled.has(translations[j-1])?'':`<option value="${j}" ${j===kiosk?'selected':''}>${s}</option>`).join('')}</select></label>`
 if(i===5)return `<p>Use as a browser source in OBS, vMix or ProPresenter. <button data-act="go-overlay">Build overlay →</button></p>`
 return ''
}
function qrCard(i=destination,large=false){
 const qr=qrcode(0,'M');qr.addData(link(i));qr.make()
 return `<section class="panel center"><div class="kicker">${networks[network]}</div><h2>${feeds[i]}</h2><small>${descriptions[i]}</small>${large?'':settingsFor(i)}
 <div class="qr${large?' enlarged':''}">${qr.createSvgTag(5,20)}</div><code>${link(i)}</code><div class="pad row centered">${btn('copy'+i,'Copy link','primary')}${btn('preview'+i,'Open preview')}${large?'':btn('expand'+i,'Enlarge QR')}</div><small>Sample address · No live feed</small></section>`
}
function operatorDetails(){
 return `<details id="certificate" class="panel"><summary>Operator panel · HTTPS & certificate</summary><p>Operator access only. Share the viewer links above with the audience.</p>${panelURLs.map((s,i)=>`<div class="line"><code class="grow">${s}</code>${btn('panelCopy'+i,'Copy URL')}${btn('operator','Open demo')}</div>`).join('')}<h3>Certificate SHA-256 fingerprint</h3><code>${fingerprint}</code><p>Self-signed · Valid until 20 January 2028. These are simulated details and cannot be used to verify a real server.</p>${btn('fingerprint','Copy fingerprint')}</details>`
}
async function copyAddress(value,label){
 try{await navigator.clipboard.writeText(value);message('Copied '+label)}
 catch{show('Copy sample value','<input readonly class="wide">');const field=modal.querySelector('input');field.value=value;field.select()}
}
function sharingView(i){
 if(kiosk>1&&!enabled.has(translations[kiosk-1]))kiosk=0
 const name=translations[firstTranslation()]
 descriptions[0]=name?name+' captions':'No translation enabled'
 descriptions[2]=name?'English and '+name:'English only'
 return [consoleView,focusView,gridView][i]()+`<div class="stack top ${i===1?'focus':''}">${i===2?'':destinations()}${operatorDetails()}</div>`
}
document.addEventListener('change',e=>{
 if(e.target.id==='screenMode'){kiosk=Number(e.target.value);refresh()}
})
