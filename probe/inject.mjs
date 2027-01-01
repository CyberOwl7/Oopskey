import fs from 'node:fs';
let pages=[];
for (let i=0;i<60;i++){ try{ pages=(await (await fetch('http://127.0.0.1:9333/json')).json()).filter(p=>p.type==='page'); if(pages.some(p=>/background|standalone/.test(p.url)))break;}catch{} await new Promise(r=>setTimeout(r,1000)); }
console.log('pages',pages.map(p=>[p.url,p.title]));
const page=pages.find(p=>/background/.test(p.url))??pages[0];
const ws=new WebSocket(page.webSocketDebuggerUrl); await new Promise(r=>ws.onopen=r);
let n=0;const call=(method,params={})=>new Promise(r=>{const id=++n;const l=e=>{const m=JSON.parse(e.data);if(m.id===id){ws.removeEventListener('message',l);r(m)}};ws.addEventListener('message',l);ws.send(JSON.stringify({id,method,params}))});
await new Promise(r=>setTimeout(r,8000));
const run=async expression=>JSON.stringify((await call('Runtime.evaluate',{expression,returnByValue:true})).result).slice(0,600);
await run(fs.readFileSync('probe/quill.js','utf8')+';0');
console.log(await run(`(()=>{const e=document.createElement('div');e.id='probe';e.style='position:fixed;inset:60px;z-index:99999;background:#fff;color:#000;font:22px Segoe UI';document.body.append(e);const q=new Quill(e,{formats:['bold']});const r=q.root;r.setAttribute('role','textbox');r.setAttribute('aria-multiline','true');r.setAttribute('aria-autocomplete','list');q.focus();setInterval(()=>{if(document.activeElement!==r)q.focus()},500);return [document.title,document.activeElement.className,r.isContentEditable,document.body.outerHTML.slice(0,300)]})()`));
process.exit(0);
