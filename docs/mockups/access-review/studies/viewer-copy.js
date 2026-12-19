// Keep viewer language local to Appearance. The shared builder still owns the
// control values, saved IDs and links used by the other study.
function useViewerCopy(){
 const find=selector=>document.querySelector(selector)
 const text=(selector,value)=>{find(selector).textContent=value}
 const labels={lower:'Bottom',top:'Top',slate:'Large text',dual:'Two languages'}
 for(const [id,label] of Object.entries(labels))config.presets[id].label=label
 const descriptions={lower:'Two lines below',top:'One line above',slate:'Six lines on black',dual:'Two labeled rows'}
 const hints={
  transparent:'Show captions without a solid background.',
  green:'Show captions on a solid green background.',
  matte:'Show white text and shading on black.',
  black:'Show captions on a solid black background.'
 }
 const groups=Array.from(document.querySelectorAll('#ovBuild legend'))
 groups[3].textContent='Text style'
 groups[4].textContent='Background'
 text('[data-ovtab="guides"]','Viewer guide')
 get('ovGuides').replaceChildren(get('viewerGuide').content.cloneNode(true))
 find('#page-overlay > .sub').remove()
 text('[data-k="stream"] [data-v="both"]','Two languages')
 text('[data-k="mode"] [data-v="rollup"]','Scroll')
 text('[data-k="mode"] [data-v="popon"]','Replace')
 text('[data-k="finals"] + span small','Show each sentence once it stops changing. This adds about a second of delay.')
 text('#ovLabelsF span','Show language names')
 text('label[for="ovSafe"]','Screen margin')
 text('label[for="ovRes"]','Screen size')
 text('#ovRes + .note','Choose a screen size to check text wrapping and spacing. The preview scales to fit.')
 text('[data-k="edge"] [data-v="plate"]','Shaded box')
 text('label[for="ovPlatec"]','Box color')
 text('label[for="ovPlate"]','Box opacity')
 text('label[for="ovColor"]','Text color')
 text('[data-k="out"] [data-v="green"]','Green')
 text('[data-k="out"] [data-v="matte"]','White on black')
 text('#ovBackdrop [data-v="program"]','Scene')
 text('#ovBackdrop [data-v="checker"]','Checkerboard')
 get('ovGuideLines').nextSibling.textContent=' Margin guide'
 get('ovSample').parentElement.querySelector('.muted').textContent='(turn off to check the empty screen)'
 find('#ovFrame iframe').title='Viewer preview'
 text('.ovlink > .lbl','Caption design')
 text('#ovOpen','Open preview')
 text('label[for="ovName"]','Design name')
 get('ovName').placeholder='Auditorium · Large text'
 text('.ovsaved h3','Saved designs')
 text('.ovsaved th:nth-child(2)','Layout')
 get('ovEditingName').nextSibling.textContent='. Save changes to update this design. '
 get('ovEditDone').textContent='New design'
 const originalConfirm=relayUI.confirm
 relayUI.confirm=prompt=>{
  const match=/^Delete the overlay “([\s\S]*)”\? Any browser source using /.exec(prompt)
  return originalConfirm(match?'Delete the design “'+match[1]+'”? Its saved link will stop working.':prompt)
 }

 // Show a readable summary in place of the technical URL, keeping the
 // builder’s original text available for manual copy if the clipboard fails.
 const summary=document.createElement('strong')
 summary.className='designSummary'
 get('ovUrl').before(summary)
 get('ovUrl').hidden=true
 const watch=(id,update)=>new MutationObserver(update).observe(get(id),{childList:true})
 watch('ovCopy',()=>{get('ovUrl').hidden=!get('ovCopy').textContent.startsWith('Press')})
 watch('ovPresets',()=>{
  for(const item of get('ovPresets').children)item.querySelector('small').textContent=descriptions[item.dataset.p]
 })
 watch('ovUrl',()=>{
  const preset=find('.ovpreset.on')?.dataset.p
  const out=find('[data-k="out"] .on')?.dataset.v
  const mode=find('[data-k="mode"] .on')?.dataset.v
  get('ovBgHint').textContent=hints[out]||''
  get('ovModeHint').textContent=mode==='rollup'?'New words move earlier lines up the screen.':'Each finished sentence replaces the previous one.'
  summary.textContent=[labels[preset],get('ovFont').value+' px',get('ovRes').selectedOptions[0].textContent].join(' · ')
 })
 watch('ovList',()=>{
  for(const [i,row] of Array.from(get('ovList').rows).entries()){
   if(row.cells.length===1)row.cells[0].textContent='No designs saved yet.'
   else row.cells[1].textContent=labels[config.overlays[i]?.settings.preset]||'Custom'
  }
 })
 watch('alert',()=>{
  if(get('alert').textContent.startsWith('Saved. The link is '))get('alert').textContent='Design saved for this rehearsal.'
 })
}
