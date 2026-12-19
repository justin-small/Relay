const languages=broadcastOptions.targets.map(t=>t.label)
const enabled=new Set(['Spanish','French'])
let findLanguage='',wordStep=0
const nativeLabels=['Español','Português','Français','Deutsch','Italiano','Русский','中文','日本語','한국어','हिन्दी','Bahasa Indonesia','Tiếng Việt','العربية','नेपाली','తెలుగు','Hmoob']
function languageList(mode){
 const list=languages.map((name,i)=>({name,i})).filter(({name,i})=>(name+' '+nativeLabels[i]).toLowerCase().includes(findLanguage.trim().toLowerCase()))
 if(mode!==2)list.sort((a,b)=>Number(enabled.has(b.name))-Number(enabled.has(a.name)))
 return list.map(({name,i})=>{
  const on=enabled.has(name)
  return `<label class="language ${on?'chosen':''}"><input type="checkbox" data-lang="${i}" ${on?'checked':''}><span>${name}<small lang="und">${nativeLabels[i]}</small></span><small class="${on?'green':''}">${on?activeFeed()?'Live':'Armed':'Off'}</small></label>`
 }).join('')||'<p>No matching language.</p>'
}
function languageView(mode){
 const on=enabled.size
 const count=`<span class="green">${on} of ${languages.length} enabled</span>`
 const tools=`<div class="between"><input id="languageSearch" type="search" placeholder="Find a language…" aria-label="Find a language"><div class="row">${btn('allLang','Select all')}${btn('clearLang','Clear')}</div></div>`
 const note=`<small>Enabled languages start with capture. Turning one off takes effect from the next line. All translations share one transcription. <a href="index.html#aimodels">AI models ↗</a></small>`
 const chosen=`<div class="row">${Array.from(enabled,name=>btn('dropLang'+languages.indexOf(name),name+' ×','on')).join('')||'<small>No translations enabled. Original captions are still available.</small>'}</div>`
 const summary=`<section class="panel stack"><div class="between"><h3>${activeFeed()?'Live translations':'Armed for capture'}</h3>${count}</div>${chosen}${note}<div class="row">${btn('go-health','Session health')}${btn('go-urls','Viewer links →','primary')}</div></section>`
 const area=`<div class="stack">${tools}<div id="languageList" class="langs l${mode}">${languageList(mode)}</div></div>`
 requestAnimationFrame(()=>{if($('languageSearch'))$('languageSearch').value=findLanguage})
 const title=heading('Target languages',mode===2?count:'')
 if(!mode)return title+`<div class="split">${area}<aside class="stack">${summary}<section class="panel stack"><small>English source · Sample</small><h3>${spoken[0][2]}</h3>${[...enabled].slice(0,2).map(name=>`<div><small>${name}</small>${sampleLines[name.toUpperCase()][1]}</div>`).join('')}</section></aside></div>`
 if(mode===1)return `<div class="focus">${title}<div class="stack">${summary}${area}</div></div>`
 return title+`<div class="stack">${note}${area}<div class="between">${btn('go-health','Session health')}${btn('go-urls','Share captions →','primary')}</div></div>`
}
let savedWords='sound check\nbackstage\ncafe',draftWords=savedWords,example='Sound check. The backstage team is ready. Welcome to our café gathering.',report=''
const foldToken=t=>t.toLowerCase().normalize('NFD').replace(/\p{M}/gu,'')
const tokens=s=>Array.from(s.matchAll(/[\p{L}\p{N}\p{M}]+/gu))
function wordData(raw=draftWords){
 const unique=new Map()
 let duplicates=0
 for(const line of raw.split(/[,\n]/)){
  const value=line.trim().replace(/\s+/g,' ')
  const key=tokens(value).map(x=>foldToken(x[0])).join(' ')
  if(!key)continue
  if(unique.has(key))duplicates++
  else unique.set(key,value)
 }
 const entries=[...unique].slice(0,1000)
 return {entries,duplicates,dropped:unique.size-entries.length}
}
function previewWords(entries,source=example){
 const parts=tokens(source)
 const rules=new Map()
 for(const [key] of entries){
  const words=key.split(' ')
  if(!rules.has(words[0]))rules.set(words[0],[])
  rules.get(words[0]).push(words)
 }
 const normalized=parts.map(x=>foldToken(x[0]))
 let out='',start=0,hits=0
 for(let i=0;i<parts.length;i++){
  const matched=rules.get(normalized[i])?.filter(words=>words.every((w,j)=>w===normalized[i+j])).sort((a,b)=>b.length-a.length)[0]
  if(!matched)continue
  out+=source.slice(start,parts[i].index)
  i+=matched.length-1
  start=parts[i].index+parts[i][0].length
  hits++
 }
 return {hits,text:(out+source.slice(start)).replace(/\s+([.,?!])/g,'$1').replace(/^\s*[.,?!]+\s*/,'').replace(/\s+/g,' ').trim()}
}
let savedEntries=wordData(savedWords).entries
function filteredSample(line){
 return previewWords(savedEntries,line).text
}
function paintWords(){
 if(page!=='blocklist'||!$('wordDraft'))return
 const {entries,duplicates,dropped}=wordData()
 const result=previewWords(entries)
 $('wordCount').textContent=`${entries.length} / 1,000 terms`+(duplicates?` · ${duplicates} duplicates`:'')+(dropped?` · ${dropped} over limit`:'')
 $('wordState').textContent=draftWords===savedWords?report||'Saved in rehearsal':'Unsaved changes'
 $('filtered').textContent=result.text||'No words left'
 $('hits').textContent=result.hits+' removed'
 $('wordDraft').value=draftWords
 $('sampleSentence').value=example
 if($('termChips')){
  $('termChips').replaceChildren(...entries.map(([,name],i)=>{
   const b=document.createElement('button')
   b.textContent=name+' ×';b.dataset.act='removeTerm'+i
   return b
  }))
 }
}
function wordView(mode){
 const edit=`<section class="panel stack"><label for="wordDraft"><h3>Words and phrases</h3><small>One per line or separated by commas</small></label><textarea id="wordDraft" rows="8" maxlength="60000" spellcheck="false"></textarea><small id="wordCount"></small></section>`
 const test=`<section class="panel stack"><h3>Test a sentence</h3><label>Before<textarea id="sampleSentence" rows="3" maxlength="1800"></textarea></label><div class="between"><small>After filtering</small><small id="hits" class="green"></small></div><div id="filtered" aria-live="polite"></div></section>`
 const file=`<section class="panel stack"><h3>Matching rules</h3><small>Relay removes whole words and phrases, ignoring case and accents. “Café” matches “cafe”. Each feed is filtered separately, so add the translation too.</small><code>blocklist.txt</code><small>The live server picks up file edits in about two seconds. This rehearsal keeps changes in memory.</small></section>`
 const save=`<div class="between saveWords"><small id="wordState" role="status"></small><div class="row">${btn('discardWords','Revert')}${btn('saveWords','Save to file','primary')}</div></div>`
 requestAnimationFrame(paintWords)
 const title=heading('Blocked words',`<small>${savedWords?savedWords.split('\n').length:0} active · Transcript and translations</small>`)
 if(!mode)return title+`<div class="split"><div class="stack">${edit}${save}</div><div class="stack">${test}${file}</div></div>`
 if(mode===1)return `<div class="focus">${title}<div class="stack">${choices('wordStep',['1  Edit list','2  Test','3  Review'],wordStep)}<div ${wordStep!==0?'hidden':''}>${edit}</div><div ${wordStep!==1?'hidden':''}>${test}</div><div ${wordStep!==2?'hidden':''}>${file}</div>${wordStep<2?btn('wordStep'+(wordStep+1),wordStep?'Review changes →':'Test the draft →'):'<div id="termChips" class="row"></div>'}${save}</div></div>`
 return title+`<div class="stack"><div class="three">${edit}<div class="stack"><section class="panel stack"><h3>Draft terms</h3><div id="termChips" class="row"></div></section>${file}</div>${test}</div>${save}</div>`
}
document.addEventListener('input',e=>{
 const x=e.target
 if(x.id==='languageSearch'){findLanguage=x.value;$('languageList').innerHTML=languageList(current)}
 if(x.id==='wordDraft'){draftWords=x.value;report='';paintWords()}
 if(x.id==='sampleSentence'){example=x.value;paintWords()}
})
document.addEventListener('change',e=>{
 const i=e.target.dataset.lang
 if(i===undefined)return
 if(e.target.checked)enabled.add(languages[i]);else enabled.delete(languages[i])
 refresh()
 document.querySelector(`[data-lang="${i}"]`)?.focus({preventScroll:true})
})
document.addEventListener('click',e=>{
 const a=e.target.closest('[data-act]')?.dataset.act||''
 const i=Number(a.match(/\d+$/)?.[0])
 switch(a.replace(/\d+$/,'')){
 case 'allLang':languages.forEach(name=>enabled.add(name));break
 case 'clearLang':enabled.clear();break
 case 'dropLang':enabled.delete(languages[i]);break
 case 'wordStep':wordStep=i;break
 case 'discardWords':draftWords=savedWords;report='Reverted to saved list';break
 case 'removeTerm':draftWords=wordData().entries.filter((_,j)=>i!==j).map(x=>x[1]).join('\n');break
 case 'saveWords':{
  const d=wordData()
  savedEntries=d.entries
  draftWords=savedWords=d.entries.map(x=>x[1]).join('\n')
  report='Saved in rehearsal'+(d.duplicates?` · ${d.duplicates} duplicates removed`:'')+(d.dropped?` · Limit reached, ${d.dropped} omitted`:'')
  break
 }
 default:return
 }
 refresh()
})
for(const name of languages){
 if(translations.includes(name))continue
 translations.push(name)
 const lines=sampleLines[name.toUpperCase()]
 spoken.push(Array.from({length:8},(_,i)=>lines[i%lines.length]))
}
function firstTranslation(){
 return translations.findIndex(name=>enabled.has(name))
}
