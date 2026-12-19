function focusView(){
 let html
 if(page==='urls')html=heading('Share captions')+`<div class="stack"><div class="between">${feedSelect()}<div><small>Audience</small>${net()}</div></div>${qrCard()}</div>`
 if(page==='modules')html=heading('Set up your venue')+`<p>Choose a module to manage its connection. Amber marks unfinished setup.</p>${filters()}<div id="results">${results(1)}</div>`
 return '<div class="focus">'+html+'</div>'
}
