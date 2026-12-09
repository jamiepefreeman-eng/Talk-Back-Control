// Talk Back Control: FOH interface.
// Talks to the Rust engine through Tauri; falls back to demo-only in a plain browser.
{
const T = window.__TAURI__;
const invoke = T ? T.core.invoke : async () => { throw new Error('Desktop app only'); };
const listen = T ? T.event.listen : async () => () => {};
const $ = s => document.querySelector(s);
const esc = s => String(s).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));

const DEFAULTS = {
  device:'', channels:[
    {id:1,name:'MD',color:'#CF8035',input:1,on:true,foh:true,thresholdDb:-42},
    {id:2,name:'Keys',color:'#5aa9e6',input:2,on:true,foh:false,thresholdDb:-42},
    {id:3,name:'Drums',color:'#8bd17c',input:3,on:true,foh:false,thresholdDb:-42},
    {id:4,name:'Bass',color:'#c792ea',input:4,on:true,foh:false,thresholdDb:-42}],
  foh:['FOH','front of house','out front','sound guy','sound desk','hey sound'],
  hi:['monitor','in-ear','in ears','wedge','more','less','click','feedback','vocal','guitar','kick','reverb','too loud',"can't hear",'stop','restart','key change','next song'],
  vocab:'', language:'en', chime:true, flash:true, any:false, fontSize:22, modelPath:'', workers:2,
  oscEnabled:false, oscHost:'192.168.1.10', oscPort:10023, oscAddress:'/talkback/foh'
};
let S = structuredClone(DEFAULTS);
let log = [], live = new Map(), alerted = new Set();
let filter = 'all', listening = false, demo = null, alertOn = false, saveT;

/* ---------- settings ---------- */
async function loadSettings(){
  try { S = {...DEFAULTS, ...(await invoke('load_settings'))}; }
  catch(e){ try { S = {...DEFAULTS, ...JSON.parse(localStorage.getItem('tbc') || '{}')}; } catch(_){} }
}
function save(){
  clearTimeout(saveT);
  saveT = setTimeout(() => {
    invoke('save_settings', {settings:S}).catch(() => { try { localStorage.setItem('tbc', JSON.stringify(S)); } catch(_){} });
  }, 400);
}

/* ---------- status ---------- */
function status(text, cls=''){ const p=$('#status'); p.className='pill '+cls; p.querySelector('span').textContent=text; p.title=text; }

/* ---------- devices ---------- */
async function refreshDevices(){
  try {
    const ds = await invoke('list_devices');
    $('#dev').innerHTML = '<option value="">System default input</option>' +
      ds.map(d => `<option value="${esc(d.name)}" ${d.name===S.device?'selected':''}>${esc(d.name)} · ${d.channels} in</option>`).join('');
    if (S.device && !ds.some(d => d.name===S.device))
      $('#dev').insertAdjacentHTML('beforeend', `<option value="${esc(S.device)}" selected>${esc(S.device)} (not connected)</option>`);
  } catch(e){ $('#devInfo').textContent = T ? 'Couldn’t list audio interfaces.' : 'Open the desktop app to use your interface. Demo works here.'; }
}
$('#btnRefresh').onclick = refreshDevices;
$('#dev').onchange = e => { S.device = e.target.value; save(); if (listening) restart(); };

/* ---------- channels ---------- */
const pct = db => Math.max(0, Math.min(100, (db + 70) / 60 * 100));
function renderChans(){
  $('#chans').innerHTML = S.channels.map(c => `<div class="ch" style="--c:${esc(c.color)}" data-id="${c.id}">
   <div class="top"><span class="lamp" id="lamp${c.id}"></span><input type="color" value="${esc(c.color)}" data-k="color" aria-label="Colour">
   <input class="name" value="${esc(c.name)}" data-k="name" aria-label="Channel name"><button class="x" data-del title="Remove channel">✕</button></div>
   <div class="opts">Input <select data-k="input">${Array.from({length:64},(_,i)=>`<option ${c.input==i+1?'selected':''}>${i+1}</option>`).join('')}</select>
   <label class="chk"><input type="checkbox" data-k="on" ${c.on?'checked':''}> Transcribe</label>
   <label class="chk"><input type="checkbox" data-k="foh" ${c.foh?'checked':''}> Calls FOH</label></div>
   <div class="meter"><i id="m${c.id}"></i><b id="t${c.id}" style="left:${pct(c.thresholdDb)}%"></b></div>
   <div class="thr">Gate <input type="range" min="-70" max="-10" step="1" value="${c.thresholdDb}" data-k="thresholdDb" aria-label="Gate threshold"><span id="tv${c.id}">${c.thresholdDb} dB</span></div>
   </div>`).join('');
  renderTabs();
}
$('#chans').addEventListener('input', e => {
  const el = e.target, box = el.closest('.ch'); if (!box || !el.dataset.k) return;
  const c = S.channels.find(x => x.id == box.dataset.id), k = el.dataset.k;
  c[k] = el.type==='checkbox' ? el.checked : (k==='input'||k==='thresholdDb') ? +el.value : el.value;
  if (k==='color') box.style.setProperty('--c', el.value);
  if (k==='thresholdDb'){ $('#t'+c.id).style.left = pct(c.thresholdDb)+'%'; $('#tv'+c.id).textContent = c.thresholdDb+' dB'; }
  save();
  if (k==='name'||k==='color'){ renderTabs(); renderFeed(); }
});
$('#chans').addEventListener('change', e => { if (listening && ['input','on','thresholdDb'].includes(e.target.dataset.k)) restart(); });
$('#chans').addEventListener('click', e => {
  if (!e.target.closest('[data-del]')) return;
  const id = +e.target.closest('.ch').dataset.id;
  S.channels = S.channels.filter(c => c.id !== id); save(); renderChans(); if (listening) restart();
});
$('#btnAddCh').onclick = () => {
  const id = Math.max(0, ...S.channels.map(c => c.id)) + 1;
  const cols = ['#e6c35a','#e5736b','#5ad1c8','#9fb3ff','#f08fc0','#b5e06a'];
  S.channels.push({id, name:'Talkback '+id, color:cols[id%cols.length], input:Math.min(64,S.channels.length+1), on:true, foh:false, thresholdDb:-42});
  save(); renderChans(); if (listening) restart();
};

/* ---------- keywords ---------- */
function renderKw(){
  $('#kwFoh').innerHTML = S.foh.map((w,i)=>`<span class="chip hot">${esc(w)}<button data-l="foh" data-i="${i}" aria-label="Remove ${esc(w)}">✕</button></span>`).join('');
  $('#kwHi').innerHTML = S.hi.map((w,i)=>`<span class="chip">${esc(w)}<button data-l="hi" data-i="${i}" aria-label="Remove ${esc(w)}">✕</button></span>`).join('');
}
document.addEventListener('click', e => { const b = e.target.closest('.chip button'); if (!b) return; S[b.dataset.l].splice(+b.dataset.i,1); save(); renderKw(); renderFeed(); });
for (const [f,l] of [['#addFoh','foh'],['#addHi','hi']])
  $(f).addEventListener('submit', e => { e.preventDefault(); const i=e.target.querySelector('input'); const v=i.value.trim(); if (v && !S[l].includes(v)){ S[l].push(v); save(); renderKw(); renderFeed(); } i.value=''; });
const rx = list => list.length ? new RegExp('\\b(' + list.map(w => w.replace(/[.*+?^${}()|[\]\\]/g,'\\$&').replace(/\s+/g,'[\\s-]+')).sort((a,b)=>b.length-a.length).join('|') + ')\\b', 'i') : null;
const markup = t => { const r = rx([...S.foh, ...S.hi]); const h = esc(t); return r ? h.replace(new RegExp(r.source,'gi'), '<mark>$1</mark>') : h; };

/* ---------- feed ---------- */
function renderTabs(){
  const t = [['all','All'],['foh','FOH calls'], ...S.channels.map(c => [String(c.id), c.name])];
  $('#tabs').innerHTML = t.map(([k,n]) => `<button data-f="${esc(k)}" class="${filter===k?'on':''}">${esc(n)}</button>`).join('');
}
$('#tabs').addEventListener('click', e => { const b=e.target.closest('button'); if(!b) return; filter=b.dataset.f; renderTabs(); renderFeed(); });
const chOf = id => S.channels.find(c => c.id === id) || {name:'Talkback', color:'#9a9a9a'};
const hhmm = d => d.toLocaleTimeString([], {hour:'2-digit', minute:'2-digit', second:'2-digit'});
function msgHTML(m){
  const c = m.reply ? {name:'FOH', color:'#bdbdbd'} : chOf(m.ch);
  const cls = [m.foh&&'foh', m.reply&&'reply', m.live&&'live'].filter(Boolean).join(' ');
  return `<div class="msg ${cls}" style="--c:${esc(c.color)}"><div class="who">${esc(c.name)} <time>${hhmm(m.t)}</time>${m.foh?'<span class="tag">CALLING FOH</span>':''}${m.live?'<span style="color:#6d6d6d;font-weight:400">talking…</span>':''}</div><div class="txt">${m.text?markup(m.text):'…'}</div></div>`;
}
let renderQ = false;
function renderFeed(){
  if (renderQ) return; renderQ = true;
  requestAnimationFrame(() => {
    renderQ = false;
    const f = $('#feed'), atBottom = f.scrollHeight - f.scrollTop - f.clientHeight < 80;
    const list = log.filter(m => filter==='all' || (filter==='foh' ? (m.foh||m.reply) : String(m.ch)===filter));
    f.innerHTML = list.length ? list.map(msgHTML).join('') :
      `<div class="empty">Waiting for talkback…<br>Press <b>Start listening</b>, or <b>Demo</b> to see it work.</div>`;
    if (atBottom || list.length < 4) f.scrollTop = f.scrollHeight;
  });
}
function checkFoh(m, key){
  const r = rx(S.foh), c = chOf(m.ch);
  if (!m.text || !r || !r.test(m.text) || !(S.any || c.foh)) return;
  m.foh = true;
  if (alerted.has(key)) { $('#alertText').textContent = '“'+m.text+'”'; return; }
  alerted.add(key); raiseAlert(c, m.text);
}
// Live phrase from the engine (or demo): create/update/finish by channel + utterance.
function speech(ch, utt, text, isFinal){
  const key = ch+':'+utt;
  let m = live.get(key);
  if (!m){ m = {t:new Date(), ch, text:'', live:true}; live.set(key, m); log.push(m); if (log.length > 3000) log.splice(0, 500); }
  if (text != null) m.text = text;
  if (isFinal){ m.live = false; live.delete(key); if (!m.text) log.splice(log.indexOf(m), 1); }
  checkFoh(m, key);
  renderFeed();
}
function dropSpeech(ch, utt){ const key=ch+':'+utt, m=live.get(key); if (!m) return; live.delete(key); const i=log.indexOf(m); if (i>=0) log.splice(i,1); renderFeed(); }

/* ---------- alert ---------- */
let actx;
function chime(){ try { actx = actx || new AudioContext(); const t = actx.currentTime;
  [880,1320].forEach((f,i) => { const o=actx.createOscillator(), g=actx.createGain(); o.frequency.value=f;
    g.gain.setValueAtTime(0,t+i*.18); g.gain.linearRampToValueAtTime(.25,t+i*.18+.02); g.gain.exponentialRampToValueAtTime(.001,t+i*.18+.35);
    o.connect(g).connect(actx.destination); o.start(t+i*.18); o.stop(t+i*.18+.4); }); } catch(e){} }
function raiseAlert(c, text){
  $('#alertWho').textContent = c.name + ' → FOH'; $('#alertText').textContent = '“'+text+'”';
  $('#alert').classList.add('show'); alertOn = true;
  if (S.chime) chime();
  if (S.flash){ document.body.classList.remove('flash'); void document.body.offsetWidth; document.body.classList.add('flash'); setTimeout(() => document.body.classList.remove('flash'), 3200); }
  if (S.oscEnabled) invoke('send_osc', {host:S.oscHost, port:+S.oscPort, address:S.oscAddress, args:[c.name, text]}).catch(e => status('OSC failed: '+e, 'error'));
}
function ack(){ $('#alert').classList.remove('show'); alertOn = false; }
$('#btnAck').onclick = ack;

/* ---------- engine ---------- */
async function start(){
  stopDemo();
  status('Loading speech model…', 'loading'); $('#btnListen').disabled = true;
  try {
    const info = await invoke('start_engine', {settings:S});
    listening = true;
    $('#devInfo').textContent = `${info.device} · ${info.channels} inputs · ${info.sampleRate ?? info.sample_rate} Hz · model ${info.model}`;
    $('#missing').textContent = info.missing.length ? 'Not on this interface: ' + info.missing.join(', ') : '';
    status('Listening · offline', 'live'); $('#btnListen').textContent = 'Stop listening';
  } catch(e){ status(String(e), 'error'); }
  $('#btnListen').disabled = false;
}
async function stop(){
  try { await invoke('stop_engine'); } catch(e){}
  listening = false; status('Stopped'); $('#btnListen').textContent = 'Start listening';
  for (const c of S.channels){ const m=$('#m'+c.id), l=$('#lamp'+c.id); if(m) m.style.width=0; if(l) l.classList.remove('open'); }
  for (const k of [...live.keys()]){ const [ch,utt]=k.split(':'); dropSpeech(+ch, utt); }
}
let restartT; function restart(){ clearTimeout(restartT); restartT = setTimeout(async () => { await stop(); start(); }, 500); }
$('#btnListen').onclick = () => {
  if (!T){ status('Open the desktop app to listen. Try Demo.', 'error'); return; }
  listening ? stop() : start();
};

listen('tbc://level', e => { for (const l of e.payload){ const m=$('#m'+l.id), lp=$('#lamp'+l.id); if(m) m.style.width=pct(l.db)+'%'; if(lp) lp.classList.toggle('open', l.open); } });
listen('tbc://speech', e => { const p=e.payload; if (p.state==='open') speech(p.ch, p.utt, null, false); else dropSpeech(p.ch, p.utt); });
listen('tbc://text', e => { const p=e.payload; if (p.final || live.has(p.ch+':'+p.utt)) speech(p.ch, p.utt, p.text, p.final); });
listen('tbc://engine', e => { const p=e.payload; if (p.state==='error') status(p.message,'error'); else if (p.state==='loading') status(p.message,'loading'); });

/* ---------- demo ---------- */
const script = [[2,'can I get a little more click in my ears'],[3,'kick is feeling good up here'],[1,'okay guys next song is Way Maker in B'],[4,'bass is fine thanks'],[1,'hey FOH can you bring the lead vocal up in the house, it sounds buried from here'],[2,'too much reverb on my vocal in the in-ears'],[1,"let's restart from the bridge"],[3,"can't hear the acoustic guitar at all in my wedge"],[1,"front of house, we're going to do a key change into the last chorus, watch for it"],[2,"thanks, that's better"]];
function stopDemo(){ if (demo){ clearInterval(demo); demo=null; $('#btnDemo').classList.remove('on'); if (!listening) status('Stopped'); } }
$('#btnDemo').onclick = () => {
  if (demo) return stopDemo(); if (listening) stop();
  let i = 0; $('#btnDemo').classList.add('on'); status('Demo · sample talkback', 'demo');
  const step = () => {
    const [n, text] = script[i % script.length], c = S.channels[(n-1) % S.channels.length]; i++;
    if (!c) return; const utt = 'demo'+i, words = text.split(' ');
    const m=$('#m'+c.id), lp=$('#lamp'+c.id); if(m) m.style.width='75%'; if(lp) lp.classList.add('open');
    speech(c.id, utt, '', false);
    setTimeout(() => speech(c.id, utt, words.slice(0, Math.ceil(words.length/2)).join(' '), false), 700);
    setTimeout(() => { speech(c.id, utt, text, true); if(m) m.style.width=0; if(lp) lp.classList.remove('open'); }, 1600);
  };
  step(); demo = setInterval(step, 3500);
};

/* ---------- replies, export ---------- */
function reply(t){ t=t.trim(); if(!t) return; log.push({t:new Date(), ch:0, text:t, reply:true}); renderFeed(); }
document.querySelectorAll('[data-q]').forEach(b => b.onclick = () => { reply(b.dataset.q); ack(); });
$('#btnReply').onclick = () => { reply($('#replyIn').value); $('#replyIn').value=''; };
$('#replyIn').onkeydown = e => { if (e.key==='Enter') $('#btnReply').click(); };
const asText = () => log.filter(m => !m.live).map(m => `[${hhmm(m.t)}] ${m.reply?'FOH':chOf(m.ch).name}${m.foh?' (FOH CALL)':''}: ${m.text}`).join('\n');
const flashBtn = (b, t, back) => { b.textContent = t; setTimeout(() => b.textContent = back, 1800); };
$('#btnCopy').onclick = async () => { try { await navigator.clipboard.writeText(asText()); flashBtn($('#btnCopy'),'Copied','Copy'); } catch(e){ flashBtn($('#btnCopy'),'Copy failed','Copy'); } };
$('#btnSave').onclick = async () => {
  const d = new Date(), p = n => String(n).padStart(2,'0');
  const name = `Talkback ${d.getFullYear()}-${p(d.getMonth()+1)}-${p(d.getDate())} ${p(d.getHours())}${p(d.getMinutes())}.txt`;
  try { const path = await invoke('save_transcript', {filename:name, text:asText()}); status('Saved to '+path); flashBtn($('#btnSave'),'Saved','Save .txt'); }
  catch(e){ const a=document.createElement('a'); a.href=URL.createObjectURL(new Blob([asText()],{type:'text/plain'})); a.download=name; a.click(); }
};
$('#btnClear').onclick = () => { log=[]; live.clear(); alerted.clear(); renderFeed(); };

/* ---------- settings panel ---------- */
function bindSettings(){
  const bind = (id, key, kind) => {
    const el = $(id); if (kind==='check') el.checked = !!S[key]; else el.value = S[key] ?? '';
    el.addEventListener(kind==='check' ? 'change' : 'input', () => {
      S[key] = kind==='check' ? el.checked : kind==='num' ? +el.value : el.value; save();
      if (key==='modelPath') checkModel();
    });
  };
  bind('#optChime','chime','check'); bind('#optFlash','flash','check'); bind('#optAny','any','check');
  bind('#vocab','vocab'); bind('#workers','workers','num'); bind('#language','language'); bind('#modelPath','modelPath');
  bind('#oscOn','oscEnabled','check'); bind('#oscHost','oscHost'); bind('#oscPort','oscPort','num'); bind('#oscAddr','oscAddress');
  $('#fs').value = S.fontSize; document.documentElement.style.setProperty('--fs', S.fontSize+'px');
  $('#fs').oninput = e => { S.fontSize = +e.target.value; document.documentElement.style.setProperty('--fs', S.fontSize+'px'); save(); };
}
async function checkModel(){
  try { const m = await invoke('model_info', {custom:S.modelPath}); $('#modelInfo').textContent = m.ok ? 'Model: '+m.path : m.message; }
  catch(e){ $('#modelInfo').textContent = ''; }
}
$('#btnOscTest').onclick = () => invoke('send_osc', {host:S.oscHost, port:+S.oscPort, address:S.oscAddress, args:['Test','Talk Back Control test']})
  .then(() => flashBtn($('#btnOscTest'),'Sent','Send test')).catch(e => flashBtn($('#btnOscTest'),'Failed: '+e,'Send test'));
$('#btnFull').onclick = async () => {
  try { if (T && T.window){ const w = T.window.getCurrentWindow(); await w.setFullscreen(!(await w.isFullscreen())); }
        else document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen(); } catch(e){}
};
document.addEventListener('keydown', e => {
  if (e.target.matches('input,select,textarea')) return;
  if (e.code==='Space' && alertOn){ e.preventDefault(); ack(); }
  else if (e.key==='l'||e.key==='L') $('#btnListen').click();
  else if (e.key==='d'||e.key==='D') $('#btnDemo').click();
  else if (e.key==='f'||e.key==='F') $('#btnFull').click();
});

(async () => {
  await loadSettings();
  bindSettings(); renderChans(); renderKw(); renderFeed(); refreshDevices(); checkModel();
})();
}
