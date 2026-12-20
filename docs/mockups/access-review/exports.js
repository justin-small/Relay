// Small, uncompressed ZIP archives made from the rehearsal transcripts.
function archive(files){
 const encoder=new TextEncoder()
 const data=[],directory=[]
 let offset=0,size=0
 const u16=n=>[n&255,(n>>>8)&255]
 const u32=n=>[...u16(n),...u16(n>>>16)]
 for(const [filename,text] of files){
  const name=encoder.encode(filename),bytes=encoder.encode(text)
  let crc=-1
  for(const b of bytes){
   crc^=b
   for(let i=0;i<8;i++)crc=(crc>>>1)^((crc&1)?0xedb88320:0)
  }
  const common=[...u16(20),...u16(0x800),0,0,0,0,...u16(33),...u32(~crc),...u32(bytes.length),...u32(bytes.length),...u16(name.length),0,0]
  const header=new Uint8Array([80,75,3,4,...common,...name])
  const entry=new Uint8Array([80,75,1,2,20,0,...common,...new Array(10).fill(0),...u32(offset),...name])
  data.push(header,bytes);directory.push(entry)
  offset+=header.length+bytes.length;size+=entry.length
 }
 const end=new Uint8Array([80,75,5,6,0,0,0,0,...u16(files.length),...u16(files.length),...u32(size),...u32(offset),0,0])
 return new Blob([...data,...directory,end],{type:'application/zip'})
}
function downloadRun(id,index){
 const run=runs.find(r=>r.id===id)
 const files=runFiles(run)
 const a=document.createElement('a')
 a.download=index?files[index][0]:`relay-rehearsal-${id}.zip`
 a.href=URL.createObjectURL(index?new Blob([files[index][1]],{type:'text/plain;charset=utf-8'}):archive(files))
 a.click()
 noteEvent('Recordings','Downloaded a recording',run.name)
 setTimeout(()=>URL.revokeObjectURL(a.href),30000)
}
function runFiles(run){
 const files=[['manifest.txt',`Rehearsal · ${run.name}\n${new Date(run.start).toISOString()}\n${run.rows.length} caption intervals\n`]]
 if(!run.rows.length)return files
 for(const name of new Set(run.rows.flatMap(row=>Object.keys(row.lines)))){
  const lines=run.rows.filter(row=>row.lines[name])
  const code=name.toUpperCase()
  files.push([`transcript-${code}.txt`,lines.map(x=>`[${duration(x.at)}] ${x.lines[name]}`).join('\n')+'\n'])
  if(name==='English')continue
  const pairs=lines.map((x,i)=>({start:x.at,source:x.lines.English,translation:x.lines[name],confidence:i%7===6?'overlap':'exact'}))
  files.push([`pairs-${code}.jsonl`,pairs.map(p=>JSON.stringify(p)).join('\n')+'\n'])
  files.push([`finetune-${code}.jsonl`,pairs.filter(p=>p.confidence==='exact').map(p=>JSON.stringify({messages:[{role:'user',content:p.source},{role:'assistant',content:p.translation}]})).join('\n')+'\n'])
 }
 return files
}
const recording={enabled:false,keep:20}
let recDraft={...recording},runSequence=0,selectedRun=1,recTab=0
const duration=n=>[Math.floor(n/3600),Math.floor(n%3600/60),Math.floor(n%60)].map(x=>String(x).padStart(2,'0')).join(':')
const runs=['Sunday service','Band rehearsal','Evening service','Volunteer training','Morning service','Sound check'].map((name,i)=>{
 const length=[186,88,164,72,128,24][i]
 const langs=['English','Spanish',...(i%2?[]:['French'])]
 return {name,id:++runSequence,start:Date.now()-[2,5,24,50,96,98][i]*3600000,short:i===1,seconds:length*5,
 rows:Array.from({length},(_,j)=>({at:j*5,lines:Object.fromEntries(langs.map(l=>[l,sampleLines[l.toUpperCase()][j%4]]))}))}
})
function beginRun(){
 noteEvent('Captions','Started capture','Session health')
 if(!recording.enabled)return
 runs.unshift({name:'Sunday service',id:++runSequence,start:Date.now(),active:true,seconds:0,rows:[]})
 selectedRun=runSequence
 runs.splice(recording.keep)
 captureLine()
}
function captureLine(){
 const run=runs[0]
 if(!run?.active||!activeFeed()||run.rows.length>=4000)return
 const lines={}
 for(const name of ['English',...enabled]){
  const line=filteredSample(spoken[translations.indexOf(name)][(tick+2)%8])
  if(line)lines[name]=line
 }
 if(lines.English)run.rows.push({at:Math.floor((Date.now()-run.start)/1000),lines})
 if(page==='recordings')document.querySelectorAll('[data-running]').forEach(x=>x.textContent=runMeta(run))
}
function finishRun(){
 const r=runs[0]
 if(r?.active){r.active=false;r.seconds=Math.floor((Date.now()-r.start)/1000)}
 noteEvent('Captions','Stopped capture','Session health')
}
function runMeta(r){
 const count=r.rows.reduce((sum,row)=>sum+Object.keys(row.lines).length,0)
 return `${r.active?'Recording':r.short?'Cut short · '+duration(r.seconds):duration(r.seconds)} · ${count} lines`
}
function runInfo(r){
 return `<div class="stack"><div><small>${stamp(r.start)}</small><h2>${r.name}</h2><small ${r.active?'data-running':''} class="${r.short?'amber':r.active?'green':''}">${runMeta(r)}</small></div>
 <div class="row">${btn('zip'+r.id,'Download ZIP','primary')}${btn('files'+r.id,'Files…')}</div>
 <button class="danger" data-act="deleteRun${r.id}" ${r.active?'disabled title="Stop capture first"':''}>Delete run</button></div>`
}
function recordSettings(){
 return `<form id="recordForm" class="panel stack"><h3>Recording settings</h3>
 <label class="inline"><input type="checkbox" id="recEnabled" ${recDraft.enabled?'checked':''}>Record each run to disk</label>
 <label>Runs kept<input class="wide" type="number" id="recKeep" required min="1" max="500" value="${recDraft.keep}"></label>
 <small>Keep 1–500 runs. Relay prunes the oldest at the next recorded start. Turning recording off keeps existing runs.</small>
 <code>recordings/</code><button class="primary">Save settings</button></form>`
}
function recordView(mode){
 const title=heading('Recordings & export','<div class="row">'+(mode===0?btn('quickRec','Settings','quickRec'):'')+btn('go-health','Session health →')+'</div>')
 const state=`<div class="between"><span class="${recording.enabled?'green':'muted'}">${runs[0]?.active?'● Recording this run':recording.enabled?'● Next run armed':'○ Recording off'}</span><small>${runs.length} saved · Keep ${recording.keep}</small></div>`
 const help=`<details class="panel"><summary>What’s in the export?</summary><p>Each Start to Stop run saves committed lines after blocked words are removed. A cut-short run keeps the lines already written.</p><p>The ZIP includes a manifest, timestamped text per language, paired JSONL with match confidence, and chat JSONL for exact matches only. Relay pairs independent feeds by time overlap. Rehearsal matches are illustrative.</p></details>`
 const selectedRecord=runs.find(r=>r.id===selectedRun)||runs[0]
 const rows=runs.map(r=>btn('inspectRun'+r.id,`<span>${r.name}<small>${stamp(r.start)}</small></span><small ${r.active?'data-running':''} class="${r.short?'amber':''}">${runMeta(r)}</small>`,'between wide recordRow '+(!mode&&r===selectedRecord?'on':''))).join('')||'<p>No runs saved. Enable recording and start capture to create one.</p>'
 if(mode===0)return title+`<div class="split"><div class="stack">${state}${rows}${help}</div><aside class="stack">${selectedRecord?`<section class="panel">${runInfo(selectedRecord)}</section>`:''}${recordSettings()}</aside></div>`
 if(mode===1)return `<div class="focus">${title}<div class="stack">${state}${choices('recTab',['Export a run','Recording settings'],recTab)}${recTab?recordSettings():rows}${help}</div></div>`
 return title+`<div class="stack">${state}<div class="three">${recordSettings()}${runs.map(r=>`<section class="panel">${runInfo(r)}</section>`).join('')}</div>${help}</div>`
}
document.addEventListener('input',e=>{
 if(e.target.id==='recKeep')recDraft.keep=e.target.value
 if(e.target.id==='recEnabled')recDraft.enabled=e.target.checked
})
document.addEventListener('submit',e=>{
 if(e.target.id!=='recordForm')return
 e.preventDefault()
 recording.enabled=recDraft.enabled
 recording.keep=Number(recDraft.keep)
 noteEvent('Recordings','Changed recording settings',`Recording ${recording.enabled?'on':'off'} · Keep ${recording.keep}`)
 refresh();message(recording.enabled?'Next start will be recorded':'Recording off for future runs')
})
document.addEventListener('click',e=>{
 const a=e.target.closest('[data-act]')?.dataset.act||''
 const n=Number(a.match(/\d+$/)?.[0])
 const r=runs.find(x=>x.id===n)
 switch(a.replace(/\d+$/,'')){
 case 'quickRec':$('recordForm').scrollIntoView({block:'center'});return
 case 'recTab':recTab=n;break
 case 'inspectRun':selectedRun=n;if(current===1||innerWidth<=780)return show('Export run',runInfo(r));refresh();revealDetails('aside');return
 case 'files':return show(r.name,`<p>Individual files · Sample data</p><div class="stack">${runFiles(r).slice(1).map(([name],j)=>`<button data-file="${j+1}" data-act="download${n}">${name}</button>`).join('')||'No lines recorded.'}${btn('zip'+n,'Download ZIP','primary')}${r.active?'':btn('deleteRun'+n,'Delete run','danger')}</div>`)
 case 'download':return downloadRun(n,Number(e.target.dataset.file))
 case 'zip':return downloadRun(n)
 case 'deleteRun':if(!r?.active)return show('Delete this recording?',`<p>${r.name} · ${stamp(r.start)}</p><p>This removes the sample transcript from this rehearsal.</p>${btn('erase'+n,'Delete recording','danger')}`);return
 case 'erase':if(!r||r.active)return
 runs.splice(runs.indexOf(r),1);noteEvent('Recordings','Deleted a recording',r.name);modal.close();message('Recording removed');break
 default:return
 }
 refresh()
})
