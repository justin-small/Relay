function gridView(){
 if(page==='urls')return heading('All viewer links',net())+`<p>Sample addresses for ${networks[network]}. Choose QR to display one code for the room.</p><section class="panel">${feeds.map((name,i)=>`<div class="line"><div class="grow"><h3>${name}</h3><small>${descriptions[i]}</small>${settingsFor(i)}</div><code class="grow">${link(i)}</code><div class="row">${btn('preview'+i,'Open preview')}${btn('expand'+i,'QR')}${btn('copy'+i,'Copy link')}</div></div>`).join('')}</section>`
 return heading('Module inventory')+filters()+'<div id="results">'+results(2)+'</div>'
}
