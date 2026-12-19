function consoleView(){
 if(page==='urls')return heading('Viewer links',net())+`<div class="two"><div class="stack" style="gap:8px">${feeds.map((name,i)=>btn('dest'+i,'<span class="between"><span>'+name+'<small>'+descriptions[i]+'</small></span>›</span>','pick '+(i===destination?'on':''))).join('')}</div>${qrCard()}</div>`
 return heading('Modules','<small>Choose a module to inspect its connection.</small>')+filters()+'<div id="results">'+results(0)+'</div>'
}
