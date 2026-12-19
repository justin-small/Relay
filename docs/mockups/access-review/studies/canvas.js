if(location.hash==='#viewer')document.title='Relay · Viewer preview'
// Resolve the same preset and typed overrides as the builder, then let viewer.js draw the feeds.
const params=new URLSearchParams(location.search)
const {defaults,presets,targets}=broadcastOptions
const preset=params.get('preset')
const setting={...defaults,...(Object.hasOwn(presets,preset)?presets[preset]:{})}
for(const key of Object.keys(defaults)){
 if(!params.has(key))continue
 const v=params.get(key)
 if(typeof defaults[key]==='boolean')setting[key]=v==='1'||v==='true'
 else if(typeof defaults[key]==='number'){
  if(Number.isFinite(+v)&&+v>=0&&+v<=30000)setting[key]=+v
 }else if(/^#?[a-z0-9_-]{1,30}$/i.test(v))setting[key]=v
}
const s=setting
s.w=Math.max(1,s.w);s.h=Math.max(1,s.h)
const style=document.documentElement.style
const rgb=(/^[0-9a-f]{6}$/i.test(s.platec)?s.platec:'000000').match(/../g).map(x=>parseInt(x,16))
const vars={w:s.w+'px',h:s.h+'px',font:s.font+'px','pad-x':Math.round(s.w*s.safe/100)+'px','pad-y':Math.round(s.h*s.safe/100)+'px',plate:s.plate,platec:rgb.join(','),color:'#'+s.color,maxw:s.maxw+'%',bg:s.bg==='transparent'?'transparent':'#'+s.bg.replace(/^#/,''),'hold-ms':s.hold+'ms'}
for(const [k,v] of Object.entries(vars))style.setProperty('--ov-'+k,v)
document.body.className=`overlay ov-hidden ov-pos-${s.pos} ov-align-${s.align} ov-font-${s.family} ov-edge-${s.edge} ov-${s.mode} ${s.matte?'overlay-matte':''}`
const lang=targets.some(t=>t.target===s.lang)?s.lang:'SPANISH'
const langs=s.stream==='both'?[lang,s.lang2&&s.lang2!==lang?s.lang2:'ENGLISH']:[s.stream==='transcription'?'ENGLISH':lang]
const demo={}
for(const key of langs){
 const label=targets.find(t=>t.target===key)?.label||'English'
 const pane=document.querySelector('template').content.cloneNode(true)
 const feed=pane.querySelector('.feed')
 const caption=pane.querySelector('.ov-label')
 if(s.labels&&langs.length>1)caption.textContent=label
 else caption.remove()
 feed.dataset.stream=key==='ENGLISH'?'transcription':'translation'
 feed.dataset.lang=key
 feed.dataset.lines=s.lines
 feed.dir=key==='ARABIC'?'rtl':'ltr'
 feed.querySelector('.log').setAttribute('aria-label',label)
 document.querySelector('.panes').append(pane)
 demo[key]=params.get('demo')==='1'&&Object.hasOwn(sampleLines,key)?sampleLines[key]:['']
}
window.RELAY={fontPx:40,sourceLanguage:'ENGLISH',sourceIso:'en',mode:s.stream,present:false,screen:false,screenLang:'',screenFont:0,overlay:true,overlayLang:lang,overlayW:s.w,overlayH:s.h,overlayFont:s.font,overlayHold:s.hold,overlayPopOn:s.mode==='popon',overlayDemo:demo}
