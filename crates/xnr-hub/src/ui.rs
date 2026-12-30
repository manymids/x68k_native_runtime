//! Local loopback (`127.0.0.1`) Management, Live Screen, & Human Approval UI
//! server (`hp5_gui_approve`, Q-10).
//!
//! Provides:
//! - Multi-VM switcher (`env.vm.list`, `env.vm.start`, `env.vm.stop`)
//! - Live VM screen (`GET /api/live/<vm_id>`, as PNG `/api/screen/<vm_id>`), text console,
//!   virtual timestamp (`vm_virtual_cycles` / `vm_frame`), quick run & typing
//! - Automatic typed HTML form generation from `ServiceContract.input_schema`
//! - `Trial -> Published` human approval screen displaying macro source, diff,
//!   test report, and `expected_source` provenance (T-14)
//! - Only for who has a token, and no request is answered for another site
//!   ([`Guard`]). A person has the one in the URL that `xnr-hub ui` prints. That of
//!   clients (MCP, `xnr-hub call`) is good for calls of services, not for approvals.
//! - Shows changes by itself: `GET /api/events` answers when something has changed,
//!   and the page then reads that anew (`/api/vms`, `/api/view/<vm_id>`)
//! - For a person to play in real time: `GET /api/live/<vm_id>` sends pictures as
//!   long as it is open, and `POST` to `start`, `pause` and `input` below it
//! - What persons did on a VM (`/api/recordings`): `start`, `end`, `keep`, `discard`,
//!   `remove` and `events` below it, none of them for clients
//! - The software to choose from (`/api/software`), and to add and remove some.
//! - Live audit log viewer (`GET /api/audit`) showing `correlation_id` chains.

use std::cell::Cell;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use xnr_platform::{AuditActorKind, CorrelationId, LifecycleState, SemVer, ServiceId};

use crate::events::Topic;
use crate::hub::{Call, Caller, Hub};
use crate::jobs::lock;
use crate::mcp::{self, Calls};
use crate::stage::Viewer;

/// Requests at one time.
const MAX_CONNECTIONS: usize = 128;
/// How long a client may be silent before its request is there.
const READ_LIMIT: Duration = Duration::from_secs(10);
const MAX_HEAD: u64 = 64 << 10;
/// Room for the 16 MiB of a file in base64.
const MAX_BODY: u64 = 24 << 20;
/// Of a request that is too large, this much is read for the answer to arrive.
const MAX_IGNORED: u64 = 64 << 20;
pub const WRONG_TOKEN: &str =
    "missing or wrong X-XNR-Token; open the URL that `xnr-hub ui` printed";
/// What clients can ask for. All of the rest is for a person.
const FOR_CLIENTS: [&str; 5] = [
    "/api/hub",
    "/api/tools",
    "/api/tool",
    "/api/tool/cancel",
    "/api/events",
];
/// How long a request for changes waits for one.
const EVENT_WAIT: Duration = Duration::from_secs(25);
/// Who looks on is told this often that all is as it was.
const SIGN_OF_LIFE: Duration = Duration::from_secs(1);
/// Who has read nothing of a picture for this long does not look on.
const STUCK: Duration = Duration::from_secs(10);

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<title>XNR Hub — Multi-VM, Live Screen &amp; Approval Console</title>
<style>
  body { font-family: system-ui, sans-serif; margin: 16px; background: #14171c; color: #e6edf3; }
  h1, h2 { margin: 8px 0; font-size: 1.1rem; }
  h1 { font-size: 1.35rem; }
  .grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px; margin-bottom: 14px; }
  .card { background: #1e232b; border: 1px solid #30363d; border-radius: 8px; padding: 14px; }
  select, input, textarea, button { background: #0d1117; color: #e6edf3; border: 1px solid #30363d; border-radius: 4px; padding: 5px 8px; margin: 3px 2px; }
  button { cursor: pointer; background: #238636; border-color: #2ea043; }
  button.sec { background: #21262d; border-color: #30363d; }
  pre { background: #0d1117; padding: 10px; border-radius: 6px; overflow-x: auto; font-size: 12px; max-height: 240px; }
  label { display: block; margin-top: 6px; font-size: 13px; }
  #stage { position: relative; margin: 8px 0; display: flex; justify-content: center; background: #000; }
  #vmScreen { display: block; width: min(100%, 1024px, 100vh); aspect-ratio: 4 / 3; background: #000; outline: none; }
  #vmScreen:focus { box-shadow: 0 0 0 2px #2ea043; }
  #tapeMark { position: absolute; top: 8px; right: 8px; opacity: .85; pointer-events: none; padding: 3px 9px; border-radius: 4px; background: #b62324; color: #fff; font-size: 13px; }
  #tapeMark.replay { background: #1f6feb; }
  #stage:fullscreen { margin: 0; align-items: center; }
  #stage:fullscreen #vmScreen { width: min(100vw, 133.33vh); box-shadow: none; }
  .row { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
  .meta { font-size: 12px; color: #8b949e; margin-top: 4px; }
  .soft { display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 8px; }
  .soft > div { border: 1px solid #30363d; border-radius: 6px; padding: 8px; }
  button:disabled { opacity: .5; cursor: default; }
  button.del { background: #21262d; border-color: #da3633; }
</style>
</head>
<body>
<h1>XNR Hub — Multi-VM, Live Screen &amp; Human Approval UI</h1>
<div id="noToken" class="card" style="border-color:#da3633; margin-bottom:14px" hidden>
  このページを開く権限を確認できません。<code>xnr-hub ui</code> の起動時に表示された
  <code>XNR_HUB_UI_URL</code>（<code>#token=</code> を含む URL 全体）から開いてください。再起動すると URL は変わります。
</div>
<div id="noHub" class="card" style="border-color:#da3633; margin-bottom:14px" hidden>
  Hub に接続できません。終了した場合は <code>xnr-hub ui</code> を実行し、表示された新しい URL を開いてください。
</div>
<div class="meta" id="hubMeta"></div>
<div class="card" style="margin-bottom:14px">
  <h2>ソフト</h2>
  <div class="soft" id="softList"></div>
  <div class="meta" id="softState" role="status"></div>
  <details style="margin-top:8px">
    <summary>ディスクイメージを登録する</summary>
    <form id="softForm" onsubmit="addSoftware(event)">
      <label>この PC 上のファイル（.xdf / .2hd / .hdf / .hds）の完全なパス:
        <input name="path" required size="60" placeholder="D:\disks\GAME.XDF"></label>
      <label>題名（省略可）: <input name="title" size="30"></label>
      <label>始めるプログラム: <input name="program" value="COMMAND.X" size="30"></label>
      <button type="submit">登録する</button>
      <span class="meta">ファイルを写して登録します。元のファイルには書き込みません。</span>
    </form>
  </details>
  <button class="sec" onclick="refreshSoftware()">一覧を読み直す</button>
</div>
<div class="grid">
  <div class="card" id="playCard" style="grid-column: 1 / -1">
    <h2>1. 画面と操作</h2>
    <div class="row">
      <select id="vmSelect" onchange="chooseVm()" aria-label="VM"></select>
      <button id="liveButton" onclick="liveAction()" disabled>遊ぶ</button>
      <button class="sec" id="freshButton" onclick="liveAction(true)" hidden>最初から始める</button>
      <button class="sec" onclick="fullScreen()">全画面</button>
      <button class="sec" onclick="takeMouse()">マウスを使う（Esc で戻る）</button>
      <label>音量 <input type="range" id="volume" min="0" max="100" value="80" oninput="setVolume()"></label>
      <button class="sec" onclick="vmAction('env.vm.start')">Start</button>
      <button class="sec" onclick="vmAction('env.vm.stop')">Stop</button>
    </div>
    <div class="meta" id="liveMeta" role="status"></div>
    <div id="stage"><canvas id="vmScreen" tabindex="0" width="768" height="512" aria-label="X68000 の画面。クリックするとキー入力が届きます"></canvas><div id="tapeMark" role="status" hidden></div></div>
    <div class="row">
      <button class="sec" id="recordButton" onclick="recordAction()" disabled>今の場面から記録する</button>
      <button class="sec" id="recordFresh" onclick="recordFresh()" disabled>プログラムの最初から記録する</button>
      <span class="meta">記録中に押したキーと打った文字は、すべてこの PC のファイルに残ります。</span>
    </div>
    <div class="meta" id="tapeMeta" role="status"></div>
    <details id="tapes">
      <summary>記録と再生</summary>
      <div class="soft" id="tapeList" style="margin-top:8px"></div>
      <div class="meta">同じ定義の VM で、記録したときと同じ操作をコマ単位でやり直します。ディスクの中身は記録に入らないため、記録の後でゲームの中で保存すると、途中から食い違うことがあります。</div>
      <pre id="tapeEvents" hidden></pre>
    </details>
    <div class="row">
      <label><input type="checkbox" id="stickIsKeys" onchange="setHands()"> 矢印・Z・X をジョイスティックにする</label>
      <label><input type="checkbox" id="padIsKeys" onchange="setHands()"> ゲームパッドを矢印・Z・X のキーにする</label>
    </div>
    <details>
      <summary>PC に無いキー、ブラウザに取られるキー</summary>
      <div class="row" id="otherKeys"></div>
    </details>
    <div class="meta" id="vmMeta">cycles: - | frame: -</div>
    <div class="meta" id="vmUnusable"></div>
    <details>
      <summary>プログラム名で動かす・文字だけの表示</summary>
      <div class="row">
        <input id="quickProg" value="HELLO.X" placeholder="Program (e.g. HELLO.X)" style="width:140px">
        <button onclick="quickRun()">Run Program</button>
        <button class="sec" onclick="quickFrames(10)">+10 Frames</button>
        <button class="sec" onclick="quickFrames(600)">+600 Frames</button>
      </div>
      <pre id="vmConsole">(console empty)</pre>
    </details>
  </div>
  <div class="card">
    <h2>2. Service Form (Auto-Generated from Contract)</h2>
    <div class="row">
      <select id="svcSelect" onchange="renderForm()"></select>
      <label style="display:inline"><input type="checkbox" id="allowTrial"> allow_trial</label>
    </div>
    <form id="svcForm" onsubmit="submitService(event)"></form>
    <pre id="svcOutput"></pre>
  </div>
</div>
<div class="grid">
  <div class="card">
    <h2>3. Trial &rarr; Published Human Approval (T-14)</h2>
    <div class="row">
      <select id="trialSelect" onchange="loadReview()"></select>
      <button class="sec" onclick="refresh()">Reload</button>
    </div>
    <pre id="reviewMeta">(no Trial macros pending)</pre>
    <pre id="reviewDiff"></pre>
    <label>Approved By: <input id="approvedBy" value="operator"></label>
    <label>Note: <input id="approveNote" value="reviewed diff and test provenance"></label>
    <button onclick="approveTrial()">Approve &rarr; Published</button>
    <pre id="approveResult"></pre>
  </div>
  <div class="card">
    <h2>4. Audit Log (<code>logs/audit.jsonl</code>)</h2>
    <button class="sec" onclick="refreshAudit()">Refresh Audit</button>
    <pre id="auditLog"></pre>
  </div>
</div>
<script>
let services = [];
let currentSchema = {};
let currentRequired = [];

// The token comes after the `#` of the printed URL, which browsers never send.
const given = new URLSearchParams(location.hash.slice(1)).get('token');
if (given) {
  sessionStorage.setItem('xnrToken', given);
  history.replaceState(null, '', location.pathname);
}
// The URL put into a tab that has the page already changes only what is after `#`.
window.addEventListener('hashchange', () => location.reload());
async function api(path, options = {}) {
  const token = sessionStorage.getItem('xnrToken') || '';
  const res = await fetch(path, {...options, headers: {...options.headers, 'X-XNR-Token': token}});
  document.getElementById('noToken').hidden = res.status !== 403;
  return res;
}
// Names from contracts are not ours: a macro must not put a script in this page.
function esc(text) {
  return String(text).replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);
}

// Writes only what is another text, so that an open list or a selection stays.
function put(id, text, how = 'textContent') {
  const el = document.getElementById(id);
  if (el.shown !== text) { el[how] = text; el.shown = text; }
}
function fill(id, options, value) {
  put(id, options.map(([key, text]) => `<option value="${esc(key)}">${esc(text)}</option>`).join(''), 'innerHTML');
  if (options.some(([key]) => key === value)) document.getElementById(id).value = value;
}

let vms = [];
async function refreshVms() {
  const res = await (await api('/api/vms')).json();
  vms = res.vms || [];
  fill('vmSelect', vms.map(v => [v.vm_id,
    `${v.vm_id} (${v.profile}, running=${v.running}${v.busy_with ? ', busy' : ''})`
  ]), document.getElementById('vmSelect').value);
  watch();
  showLive();
  put('vmUnusable', Object.entries(res.unusable || {})
    .map(([vm, why]) => `使えない VM ${vm}: ${why}`).join('\n'));
  showSoftware();
}

// What a person calls, or the reason why not.
async function call(service_id, args, detach = false) {
  const res = await (await api('/api/call', {
    method: 'POST', headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({service_id, detach, arguments: args})
  })).json();
  if (res.error) throw new Error(res.error);
  return res;
}
const said = text => { document.getElementById('softState').textContent = text; };

let software = [];
async function refreshSoftware() {
  const res = await (await api('/api/software')).json();
  software = res.software || [];
  if (res.error) said(res.error);
  showSoftware();
}
const vmOf = id => vms.find(v => v.software === id);
// Where a machine was, when it is stopped and that is saved.
const canResume = vm => !!(vm && !vm.running && vm.saved);
const savedText = vm => `続きを保存した時刻: ${new Date(vm.saved.at_ms).toLocaleString()}`;
const over = title => `${title} には続きから遊べる場面が残っています。最初から始めると、次に一時停止か停止をしたときにその場面は上書きされ、元に戻せません。最初から始めますか？`;
function showSoftware() {
  // By its place in the list: a name can have anything in it.
  const items = software.map((s, at) => {
    const vm = vmOf(s.id);
    const drives = Object.entries(s.drives || {}).map(([k, v]) => `${k}: ${v}`).join(', ');
    const state = !s.usable ? `使えません: ${s.why}`
      : `${s.program} | ${drives}` + (vm ? ` | VM ${vm.vm_id}${vm.running ? '（起動中）' : ''}` : '');
    return `<div><b>${esc(s.title)}</b>` +
      (s.hint ? `<div class="meta">${esc(s.hint)}</div>` : '') +
      `<div class="meta">${esc(state)}</div>` +
      (canResume(vm) ? `<div class="meta">${esc(savedText(vm))}</div><button onclick="play(${at}, true)"${starting ? ' disabled' : ''}>続きから</button>` : '') +
      `<button${canResume(vm) ? ' class="sec"' : ''} onclick="play(${at})"${s.usable && !starting ? '' : ' disabled'}>${vm ? '最初から始める' : '始める'}</button>` +
      (vm ? `<button class="del" onclick="destroy(${at})">VM を消す</button>` : '') + '</div>';
  });
  put('softList', items.join('') ||
    '<div class="meta">まだありません。下で登録するか、環境の software フォルダーに置いてください。</div>', 'innerHTML');
}
// A name for the machine that is allowed and that nothing has.
function nameFor(id) {
  const base = id.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^[-_]+|-+$/g, '').slice(0, 50) || 'soft';
  for (let n = 1;; n++) {
    const name = n === 1 ? base : `${base}-${n}`;
    if (!vms.some(v => v.vm_id === name)) return name;
  }
}
let starting = false;
async function play(at, resume = false) {
  const s = software[at];
  if (!s || starting) return;
  starting = true;
  soundOn().catch(() => {});
  showSoftware();
  try {
    await refreshVms();
    let vm = vmOf(s.id);
    if (vm && vm.running && !confirm(`${s.title} は起動中です。今の場面を捨てて、最初から始めますか？`)) return;
    if (!resume && canResume(vm) && !confirm(over(s.title))) return;
    if (vm && !await free(vm)) return;
    if (!vm) {
      said('ディスクを写しています…');
      vm = await call('env.vm.create', {vm_id: nameFor(s.id), software: s.id});
    }
    await refreshVms();
    document.getElementById('vmSelect').value = vm.vm_id;
    document.getElementById('quickProg').value = vm.program;
    chooseVm();
    if (resume) await call('env.vm.resume', {vm_id: vm.vm_id});
    await live(vm.vm_id, 'start', resume ? {} : {path: vm.program});
    said(`${s.title} を VM ${vm.vm_id} で${resume ? '続きから' : ''}始めました。`);
    canvas.scrollIntoView({block: 'nearest'});
    canvas.focus();
  } catch (e) {
    said(`${s.title} を始められません: ${e.message}`);
  } finally {
    starting = false;
    showSoftware();
  }
}
const lost = vm => `VM ${vm} を消します。ゲームの中で保存したデータも消え、元に戻せません。よろしいですか？`;
async function destroy(at) {
  const s = software[at], vm = s && vmOf(s.id);
  if (!vm || !confirm(lost(vm.vm_id))) return;
  try {
    if (vm.running) await call('env.vm.stop', {vm_id: vm.vm_id, force: true});
    await call('env.vm.destroy', {vm_id: vm.vm_id});
    said(`VM ${vm.vm_id} を消しました。ソフトは一覧に残っています。`);
  } catch (e) {
    said(e.message);
  }
}
async function addSoftware(ev) {
  ev.preventDefault();
  const form = ev.target;
  // Windows puts quotes around a path that is copied.
  const asked = {path: form.path.value.trim().replace(/^"(.*)"$/, '$1'),
    title: form.title.value, program: form.program.value};
  said('写しています…');
  const res = await (await api('/api/software/add', {
    method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(asked)
  })).json();
  said(res.error ? `登録できません: ${res.error}` : `${res.title} を登録しました。`);
  if (!res.error) form.reset();
}

async function refreshHub() {
  const hub = await (await api('/api/hub')).json();
  put('hubMeta', `running VMs: ${(hub.running_vms || []).length} | jobs under way: ${hub.jobs_under_way ?? '-'}`);
}

// A new list must not change what is being filled in or approved.
async function refreshServices() {
  const res = await (await api('/api/services')).json();
  services = res.services || [];
  const key = s => `${s.service_id}@${s.version}`;
  const chosen = document.getElementById('svcSelect').value;
  fill('svcSelect', services.map(s => [key(s), `${key(s)} [${s.lifecycle}]`]), chosen);
  if (document.getElementById('svcSelect').value !== shownForm) await renderForm();

  const trial = document.getElementById('trialSelect').value;
  const trials = services.filter(s => s.lifecycle === 'trial').map(s => [key(s), key(s)]);
  if (trials.length && (trial || reviewed === '') && !trials.some(([k]) => k === trial)) {
    // Not simply the next one, which nobody has looked at.
    trials.unshift(['', '(choose one)']);
  }
  fill('trialSelect', trials, trial);
  await loadReview();
}

async function refresh() {
  await Promise.all([refreshHub(), refreshVms(), refreshServices(), refreshAudit()]);
  watch();
  await showScreen();
}

// The text of the screen. It starts no VM and is not in the audit log.
let viewing = false;
async function showScreen() {
  const vm = chosenVm();
  if (!vm || viewing || isLive()) return;
  viewing = true;
  try {
    const res = await (await api(`/api/view/${encodeURIComponent(vm)}?text`)).json();
    if (chosenVm() !== vm) return;
    put('vmMeta', res.error ? 'screen: ' + res.error : res.running === false ? `vm=${vm} | stopped`
      : `vm=${vm} | cycles=${res.vm_virtual_cycles ?? '-'} | frame=${res.vm_frame ?? '-'}`);
    put('vmConsole', res.console || '(console empty)');
  } finally {
    viewing = false;
    if (chosenVm() !== vm) showScreen().catch(() => {});
  }
}

const canvas = document.getElementById('vmScreen');
const chosenVm = () => document.getElementById('vmSelect').value;
// Who looks at which VM: this page, by one answer that never ends.
let watching = null;
const isLive = () => !!(watching && watching.status && watching.status.live);

function chooseVm() {
  watch();
  showLive();
  return showScreen();
}
function watch() {
  const vm = chosenVm();
  if (watching && watching.vm === vm) return;
  leave();
  if (!vm || document.hidden) return;
  watching = {vm, stop: new AbortController(), status: null};
  look(watching);
}
function leave() {
  letGo();
  quiet();
  if (watching) watching.stop.abort();
  watching = null;
  newest = null;
  canvas.getContext('2d').clearRect(0, 0, canvas.width, canvas.height);
}
async function look(on) {
  while (watching === on) {
    try {
      const res = await api(`/api/live/${encodeURIComponent(on.vm)}`, {signal: on.stop.signal});
      if (res.ok) await readMessages(on, res.body.getReader());
    } catch (_) { /* the hub or the VM is gone, or nobody wants to see it */ }
    if (watching !== on) return;
    on.status = null;
    held.clear();
    quiet();
    showLive();
    await pause(1000);
  }
}
// Each message has 16 bytes before it, the last four of them its length.
async function readMessages(on, reader) {
  const head = new Uint8Array(16);
  let body = null, got = 0;
  for (;;) {
    const {done, value} = await reader.read();
    if (done || watching !== on) return;
    for (let at = 0; at < value.length;) {
      const into = body || head;
      const part = value.subarray(at, at + into.length - got);
      into.set(part, got);
      got += part.length;
      at += part.length;
      if (got < into.length) break;
      got = 0;
      if (!body) {
        body = new Uint8Array(new DataView(head.buffer).getUint32(12, true));
        if (body.length) continue;
      }
      message(on, head, body);
      body = null;
    }
  }
}
function message(on, head, body) {
  if (head[3] === 80) { // XNRP
    const view = new DataView(head.buffer);
    const first = !newest;
    newest = {wide: view.getUint16(4, true), high: view.getUint16(6, true), dots: new Uint16Array(body.buffer)};
    if (first) requestAnimationFrame(draw);
    return;
  }
  if (head[3] === 83) { // XNRS
    if (speaker.node) speaker.node.port.postMessage(new Int16Array(body.buffer), [body.buffer]);
    return;
  }
  const before = on.status;
  on.status = JSON.parse(new TextDecoder().decode(body));
  // Another one than before holds nothing.
  if (!before || before.viewer !== on.status.viewer || !on.status.live) held.clear();
  if (!on.status.live) quiet();
  if (!on.status.running) canvas.getContext('2d').clearRect(0, 0, canvas.width, canvas.height);
  if (document.hidden && !on.status.live) leave();
  showLive();
  if (before && before.live && !on.status.live) showScreen().catch(() => {});
}

// Only the newest picture is drawn, when the browser is ready for it.
let newest = null, image = null;
const colours = new Uint32Array(65536).map((_, dot) => {
  const five = part => part << 3 | part >> 2, green = dot >> 5 & 63;
  return (255 << 24 | five(dot & 31) << 16 | (green << 2 | green >> 4) << 8 | five(dot >> 11)) >>> 0;
});
function draw() {
  if (!newest) return;
  const {wide, high, dots} = newest;
  newest = null;
  if (canvas.width !== wide || canvas.height !== high) { canvas.width = wide; canvas.height = high; image = null; }
  image = image || canvas.getContext('2d').createImageData(wide, high);
  const to = new Uint32Array(image.data.buffer);
  for (let at = 0; at < dots.length; at++) to[at] = colours[dots[at]];
  canvas.getContext('2d').putImageData(image, 0, 0);
}

// The sound between the game and the speaker, as Stock.cs of the Windows app has it.
// The two have clocks of their own, so what is taken goes a little faster when much
// waits and slower when little does: 0.5 % at most, which nobody hears.
const stock = () => {
  const RATE = 62500, WANTED = RATE * 0.06, ROOM = WANTED * 4;
  registerProcessor('stock', class extends AudioWorkletProcessor {
    constructor() {
      super();
      this.ring = new Float32Array(ROOM * 2);
      this.first = this.stored = this.between = this.usual = 0;
      this.flows = false;
      this.late = this.dropped = 0;
      this.tellAt = 0;
      this.port.onmessage = ({data}) => { if (data) this.put(data); else this.rest(); };
    }
    // The game stands still on purpose, so silence is no fault.
    rest() {
      this.stored = this.between = 0;
      this.flows = false;
    }
    put(sound) {
      for (let at = 0; at + 1 < sound.length; at += 2) {
        if (this.stored === ROOM) {
          // What is this late would stay late: keep what is wanted.
          const gone = ROOM - WANTED;
          this.first = (this.first + gone) % ROOM;
          this.stored -= gone;
          this.dropped += gone;
        }
        const end = (this.first + this.stored++) % ROOM * 2;
        this.ring[end] = sound[at] / 32768;
        this.ring[end + 1] = sound[at + 1] / 32768;
      }
    }
    take(left, right) {
      if (!this.flows) {
        if (this.stored < WANTED) return;
        this.flows = true;
        this.usual = this.stored;
      }
      const pace = RATE / sampleRate, {ring} = this;
      // What waits, without the steps of the pieces: over about half a second.
      this.usual += (this.stored - this.usual) * Math.min(1, left.length * pace / (RATE / 2));
      const over = Math.max(-1, Math.min(1, (this.usual - WANTED) / WANTED * 2));
      const step = pace * (1 + over * 0.005);
      for (let at = 0; at < left.length; at++) {
        if (this.stored < 2) {
          this.flows = false;
          this.late++;
          return;
        }
        const one = this.first * 2, two = (this.first + 1) % ROOM * 2, far = this.between;
        left[at] = ring[one] * (1 - far) + ring[two] * far;
        right[at] = ring[one + 1] * (1 - far) + ring[two + 1] * far;
        this.between += step;
        const whole = Math.min(Math.floor(this.between), this.stored);
        this.between -= Math.floor(this.between);
        this.first = (this.first + whole) % ROOM;
        this.stored -= whole;
      }
    }
    process(_, [[left, right]]) {
      this.take(left, right);
      if (currentTime >= this.tellAt) {
        this.tellAt = currentTime + 1;
        this.port.postMessage({late: this.late, dropped: this.dropped, waits: this.stored / RATE * 1000});
      }
      return true;
    }
  });
};
// A browser lets a page be heard only after the person has clicked or pressed a key.
const speaker = {context: null, node: null, gain: null, told: null};
async function soundOn() {
  if (speaker.context) {
    if (speaker.context.state !== 'running') speaker.context.resume().catch(() => {});
    return;
  }
  // Not each browser takes the rate of the machine. The stock makes any other of it.
  try { speaker.context = new AudioContext({sampleRate: 62500, latencyHint: 'interactive'}); }
  catch (_) { speaker.context = new AudioContext({latencyHint: 'interactive'}); }
  const {context} = speaker;
  context.onstatechange = showLive;
  const code = URL.createObjectURL(new Blob([`(${stock})()`], {type: 'text/javascript'}));
  try {
    await context.audioWorklet.addModule(code);
    speaker.gain = context.createGain();
    speaker.gain.connect(context.destination);
    setVolume();
    const node = new AudioWorkletNode(context, 'stock', {numberOfInputs: 0, outputChannelCount: [2]});
    node.port.onmessage = ({data}) => { speaker.told = data; };
    node.connect(speaker.gain);
    speaker.node = node;
  } catch (e) {
    said(`音を出せません: ${e.message}`);
  } finally {
    URL.revokeObjectURL(code);
  }
}
function quiet() {
  if (speaker.node) speaker.node.port.postMessage(null);
}
function setVolume() {
  const {value} = document.getElementById('volume');
  localStorage.setItem('volume', value);
  // As loud as it seems, not as strong as it is.
  if (speaker.gain) speaker.gain.gain.value = (value / 100) ** 2;
}
document.getElementById('volume').value = localStorage.getItem('volume') ?? 80;
for (const what of ['pointerup', 'keydown']) {
  document.addEventListener(what, () => { if (isLive()) soundOn().catch(() => {}); }, true);
}

function showLive() {
  const vm = vms.find(v => v.vm_id === chosenVm());
  const button = document.getElementById('liveButton');
  const live = isLive();
  const what = live ? '一時停止' : !vm ? '遊ぶ' : vm.busy_with && !vm.live ? '取り消して遊ぶ'
    : vm.running ? '続ける' : vm.saved ? '続きから' : '始める';
  if (button.textContent !== what) button.textContent = what;
  button.disabled = !vm || (!live && !vm.running && !vm.program && !vm.saved);
  document.getElementById('freshButton').hidden = !canResume(vm) || !vm.program;
  const s = watching && watching.status;
  showTapeNow(vm);
  const replay = s && s.tape && 'replayed' in s.tape;
  put('liveMeta', live
    ? `${replay ? '記録を再生しています。操作すると、そこから自分で続けられます' : '遊んでいます'}: ${s.frames} コマ、遅れ ${s.late} コマ、最長 ${s.worst_ms} ms` +
      (!speaker.context || speaker.context.state !== 'running' ? ' ｜ 画面をクリックすると音が出ます'
        : speaker.told ? `、音切れ ${speaker.told.late} 回` : '') +
      (document.activeElement === canvas ? '' : ' ｜ 画面をクリックするとキー入力が届きます')
    : vm && vm.busy_with && !vm.live ? `${vm.busy_with} が動かしています（見ているだけです）`
    : !vm ? '' : [
      vm.running ? '止まっています' : '',
      howItEnded(s && s.replay_end),
      vm.not_saved ? `今の場面は保存できていません: ${vm.not_saved}` : vm.saved ? savedText(vm) : ''
    ].filter(Boolean).join(' ｜ '));
}
async function live(vm, what, asked = {}) {
  const res = await (await api(`/api/live/${encodeURIComponent(vm)}/${what}`, {
    method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(asked)
  })).json();
  if (res.error) throw new Error(res.error);
  return res;
}
// What persons did: those that have a name, and those that wait for one.
let tapes = [], unnamed = [];
const tellTape = text => put('tapeMeta', text);
// Frames of the machine, of which there are about 55.46 in a second.
const time = frames => {
  const all = Math.round(frames / 55.46);
  return `${Math.floor(all / 60)}:${String(all % 60).padStart(2, '0')}`;
};
async function refreshTapes() {
  const res = await (await api('/api/recordings')).json();
  tapes = res.recordings || [];
  unnamed = res.unnamed || [];
  if (res.error) tellTape(res.error);
  showTapes();
}
function showTapes() {
  const what = t => `${t.program} | ${time(t.frames)}（${t.frames} コマ、操作 ${t.events} 件）| ` +
    `${t.from === 'scene' ? '途中の場面から' : '最初から'} | ${new Date(t.made_at_ms).toLocaleString()}`;
  const waits = unnamed.map((t, at) => `<div style="border-color:#da3633"><b>名前の無い記録</b>` +
    `<div class="meta">VM ${esc(t.vm_id)} | ${esc(what(t))}</div>` +
    `<input id="tapeName${at}" size="20" maxlength="64" placeholder="名前" aria-label="記録の名前">` +
    `<button onclick="keepTape(${at})">名前を付けて残す</button>` +
    `<button class="del" onclick="dropTape(${at})">捨てる</button></div>`);
  const kept = tapes.map((t, at) => `<div><b>${esc(t.name)}</b>` + (t.usable
    ? `<div class="meta">${esc(what(t))}</div>` +
      `<div class="meta">${t.vms.length ? '再生できる VM: ' + esc(t.vms.join(', ')) : '同じ定義の VM がありません'}</div>` +
      `<button onclick="replayTape(${at})"${t.vms.length ? '' : ' disabled'}>再生する</button>` +
      `<button class="sec" onclick="readTape(${at})">操作を見る</button>`
    : `<div class="meta">使えません: ${esc(t.why)}</div>`) +
    `<button class="del" onclick="removeTape(${at})">消す</button></div>`);
  put('tapeList', [...waits, ...kept].join('') || '<div class="meta">まだありません。</div>', 'innerHTML');
  if (waits.length) document.getElementById('tapes').open = true;
}
async function change(what, asked) {
  const res = await (await api(`/api/recordings/${what}`, {
    method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(asked)
  })).json();
  if (res.error) throw new Error(res.error);
  return res;
}
// Does something with a recording, and says why it can not be done.
async function withTape(todo) {
  try { await todo(); } catch (e) { tellTape(e.message); }
}
const keepTape = at => withTape(async () => {
  const name = document.getElementById(`tapeName${at}`).value;
  const done = await change('keep', {vm: unnamed[at].vm_id, name});
  tellTape(`「${done.name}」として残しました。`);
});
const dropTape = at => withTape(async () => {
  if (!confirm('この記録を捨てます。元に戻せません。よろしいですか？')) return;
  await change('discard', {vm: unnamed[at].vm_id});
  tellTape('記録を捨てました。');
});
const removeTape = at => withTape(async () => {
  const {name} = tapes[at];
  if (!confirm(`記録「${name}」を消します。元に戻せません。よろしいですか？`)) return;
  await change('remove', {name});
  document.getElementById('tapeEvents').hidden = true;
  tellTape(`記録「${name}」を消しました。`);
});
const readTape = at => withTape(async () => {
  const {events} = await change('events', {name: tapes[at].name});
  const lines = events.split('\n'), el = document.getElementById('tapeEvents');
  el.textContent = '[コマ, 種類, …]\n' + lines.slice(0, 2000).join('\n') +
    (lines.length > 2001 ? `\n… 全 ${lines.length - 1} 件` : '');
  el.hidden = false;
});
const losesScene = vm => (vm.running || vm.saved) &&
  !confirm(`VM ${vm.vm_id} の今の場面は失われ、続きから遊べる場面も上書きされます。よろしいですか？`);
const recordAction = () => withTape(async () => {
  const vm = chosenVm();
  if (tapeNow() && 'recorded' in tapeNow()) {
    const done = await change('end', {vm});
    tellTape(`記録を終えました（${time(done.frames)}、操作 ${done.events} 件）。下で名前を付けるか、捨ててください。`);
    return;
  }
  await change('start', {vm});
  tellTape('');
  canvas.focus();
});
// What takes the place of what is there now.
async function begin(id, asked) {
  soundOn().catch(() => {});
  await refreshVms();
  const vm = vms.find(v => v.vm_id === id);
  if (!vm || losesScene(vm) || !await free(vm)) return;
  document.getElementById('vmSelect').value = id;
  chooseVm();
  tellTape('');
  canvas.focus();
  await live(id, 'start', asked(vm));
}
const recordFresh = () => withTape(() => begin(chosenVm(), vm => ({path: vm.program, record: true})));
const replayTape = at => withTape(() => {
  const {name, vms: fit} = tapes[at];
  const id = fit.includes(chosenVm()) ? chosenVm() : fit[0];
  return begin(id, () => ({recording: name}));
});
const tapeNow = () => watching && watching.status && watching.status.tape;
function showTapeNow(vm) {
  const now = tapeNow(), records = !!(now && 'recorded' in now), replays = !!(now && 'replayed' in now);
  const mark = document.getElementById('tapeMark');
  mark.hidden = !now;
  mark.className = replays ? 'replay' : '';
  put('tapeMark', records ? `● 記録中 ${time(now.recorded)}` : replays ? `▶ 再生中 ${time(now.replayed)} / ${time(now.of)}` : '');
  const button = document.getElementById('recordButton');
  put('recordButton', records ? '記録を終える' : '今の場面から記録する');
  button.className = records ? 'del' : 'sec';
  button.disabled = !vm || replays || (!records && !vm.running);
  document.getElementById('recordFresh').disabled = !vm || !!now || !vm.program;
}
// How the last replay ended, or what went wrong in a play.
function howItEnded(end) {
  if (!end) return '';
  if (end.error) return `止まりました: ${end.error}`;
  const {how} = end;
  if (end.stop_reason === 'replayed') {
    return `再生が終わりました。${how.state_checked ? '機械の状態まで、記録したときと同じです' : '画面と時間は、記録したときと同じです'}`;
  }
  if (end.stop_reason === 'differs') {
    return `再生を止めました。${how.same_until_frame} コマ目（${time(how.same_until_frame)}）までは同じで、その後が記録と食い違います`;
  }
  return `再生を ${how.frame} コマ目で止めました`;
}

// Whoever moves it now ends. `false` when the person does not want that.
async function free(vm) {
  if (!vm.busy_with) return true;
  if (vm.live) { await live(vm.vm_id, 'pause'); return true; }
  if (!confirm(`${vm.busy_with} が動かしています。取り消して遊びますか？`)) return false;
  await call('job.cancel', {job_id: vm.busy_with});
  return true;
}
async function liveAction(fresh = false) {
  const id = chosenVm();
  soundOn().catch(() => {});
  try {
    if (isLive()) { await live(id, 'pause'); return; }
    await refreshVms();
    const vm = vms.find(v => v.vm_id === id);
    const resume = canResume(vm) && !fresh;
    if (canResume(vm) && fresh && !confirm(over(`VM ${id}`))) return;
    if (!vm || !await free(vm)) return;
    canvas.focus();
    if (resume) await call('env.vm.resume', {vm_id: id});
    await live(id, 'start', vm.running || resume ? {} : {path: vm.program});
  } catch (e) {
    said(e.message);
  }
}
function fullScreen() {
  document.getElementById('stage').requestFullscreen().then(() => {
    canvas.focus();
    // Some browsers give the page more keys then.
    if (navigator.keyboard && navigator.keyboard.lock) navigator.keyboard.lock().catch(() => {});
  }).catch(() => {});
}
function takeMouse() {
  canvas.focus();
  const asked = canvas.requestPointerLock();
  if (asked) asked.catch(() => {});
}

// The keys of an X68000 by the place of the key on a Japanese keyboard, and what
// each thing that is down holds: a key, or a switch of a stick.
const keyNumbers = {
  Minus: 0x0C, Equal: 0x0D, IntlYen: 0x0E, Backspace: 0x0F, Tab: 0x10, BracketLeft: 0x1B, BracketRight: 0x1C,
  Enter: 0x1D, Semicolon: 0x27, Quote: 0x28, Backslash: 0x29, Comma: 0x31, Period: 0x32, Slash: 0x33, IntlRo: 0x34,
  Space: 0x35, Home: 0x36, Delete: 0x37, PageDown: 0x38, PageUp: 0x39, End: 0x3A, ArrowLeft: 0x3B, ArrowUp: 0x3C,
  ArrowRight: 0x3D, ArrowDown: 0x3E, NumpadDivide: 0x40, NumpadMultiply: 0x41, NumpadSubtract: 0x42, Numpad7: 0x43,
  Numpad8: 0x44, Numpad9: 0x45, NumpadAdd: 0x46, Numpad4: 0x47, Numpad5: 0x48, Numpad6: 0x49, Numpad1: 0x4B,
  Numpad2: 0x4C, Numpad3: 0x4D, NumpadEnter: 0x4E, Numpad0: 0x4F, NumpadDecimal: 0x51, CapsLock: 0x5D, Insert: 0x5E,
  Pause: 0x61, ShiftLeft: 0x70, ShiftRight: 0x70, ControlLeft: 0x71, ControlRight: 0x71, Escape: 0x01
};
[...'1234567890'].forEach((c, at) => { keyNumbers['Digit' + c] = 0x02 + at; });
[...'QWERTYUIOP'].forEach((c, at) => { keyNumbers['Key' + c] = 0x11 + at; });
[...'ASDFGHJKL'].forEach((c, at) => { keyNumbers['Key' + c] = 0x1E + at; });
[...'ZXCVBNM'].forEach((c, at) => { keyNumbers['Key' + c] = 0x2A + at; });
for (let n = 1; n <= 10; n++) keyNumbers['F' + n] = 0x62 + n;
const switches = {up: 0x01, down: 0x02, left: 0x04, right: 0x08, a: 0x40, b: 0x20};
const insteadOf = {up: 0x3C, down: 0x3E, left: 0x3B, right: 0x3D, a: 0x2A, b: 0x2B};
const stickKeys = {ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right', KeyZ: 'a', KeyX: 'b'};
const others = [['ESC', 0x01], ['HELP', 0x54], ['COPY', 0x62], ['BREAK', 0x61], ['CLR', 0x3F], ['OPT.1', 0x72], ['OPT.2', 0x73],
  ['XF1', 0x55], ['XF2', 0x56], ['XF3', 0x57], ['XF4', 0x58], ['XF5', 0x59], ['テンキーの =', 0x4A], ['テンキーの ,', 0x50],
  ['かな', 0x5A], ['ローマ字', 0x5B], ['コード入力', 0x5C], ['ひらがな', 0x5F], ['全角', 0x60], ['記号入力', 0x52], ['登録', 0x53],
  ...Array.from({length: 10}, (_, at) => [`F${at + 1}`, 0x63 + at])];
const held = new Map();
const sameAs = (one, two) => one.key === two.key && one.port === two.port && one.name === two.name;

// What was done goes in one request at a time, so that nothing overtakes it.
let doings = [], sending = false;
function tell(event) {
  if (!isLive()) return;
  const last = doings[doings.length - 1];
  if (event[0] === 'm' && last && last[0] === 'm') {
    last[1] = way(last[1] + event[1]);
    last[2] = way(last[2] + event[2]);
  } else {
    doings.push(event);
  }
  if (!sending) sendDoings();
}
const way = n => Math.max(-32768, Math.min(32767, Math.round(n)));
async function sendDoings() {
  sending = true;
  while (doings.length) {
    const events = doings.splice(0, 200);
    if (!isLive()) continue;
    try { await live(watching.vm, 'input', {viewer: watching.status.viewer, events}); } catch (_) { /* it ended meanwhile */ }
  }
  sending = false;
}
// A game pad changes several switches at once, and the guest hears of that once.
let together = null;
function tellStick(port) {
  if (together) { together.add(port); return; }
  let bits = 0;
  for (const what of held.values()) if (what.port === port) bits |= switches[what.name];
  tell(['p', port, bits]);
}
function goesDown(place, what) {
  const again = held.has(place), other = [...held.values()].some(one => sameAs(one, what));
  held.set(place, what);
  // A key says it again and again, but for those that are only held.
  if (what.key) { if (!other || again && what.key < 0x5A) tell(['k', what.key, true]); }
  else if (!other) tellStick(what.port);
}
function goesUp(place) {
  const what = held.get(place);
  if (!what) return;
  held.delete(place);
  if ([...held.values()].some(one => sameAs(one, what))) return;
  if (what.key) tell(['k', what.key, false]); else tellStick(what.port);
}
function letGo() {
  for (const place of [...held.keys()]) goesUp(place);
  if (buttons) { buttons = 0; tell(['b', 0]); }
}

canvas.addEventListener('keydown', ev => {
  if (!isLive() || ev.metaKey) return;
  const name = document.getElementById('stickIsKeys').checked && stickKeys[ev.code];
  const key = keyNumbers[ev.code];
  if (!name && !key) return;
  ev.preventDefault();
  // Of two SHIFT keys that go up some systems tell only one.
  if (key !== 0x70 && !ev.shiftKey) { goesUp('ShiftLeft'); goesUp('ShiftRight'); }
  goesDown(ev.code, held.get(ev.code) || (name ? {port: 0, name} : {key}));
});
canvas.addEventListener('keyup', ev => {
  if (held.has(ev.code)) ev.preventDefault();
  goesUp(ev.code);
});
canvas.addEventListener('focus', showLive);
canvas.addEventListener('blur', () => { letGo(); showLive(); });
window.addEventListener('blur', letGo);
document.addEventListener('visibilitychange', () => {
  if (!document.hidden) { watch(); return; }
  letGo();
  // Who plays goes on in the background, who only looks does not keep the hub.
  if (!isLive()) leave();
});
window.addEventListener('beforeunload', ev => { if (isLive()) ev.preventDefault(); });

let buttons = 0;
const hasMouse = () => document.pointerLockElement === canvas;
canvas.addEventListener('mousemove', ev => { if (hasMouse()) tell(['m', way(ev.movementX), way(ev.movementY)]); });
for (const [what, down] of [['mousedown', true], ['mouseup', false]]) {
  canvas.addEventListener(what, ev => {
    const bit = {0: 1, 2: 2}[ev.button];
    if (!hasMouse() || !bit) return;
    ev.preventDefault();
    buttons = down ? buttons | bit : buttons & ~bit;
    tell(['b', buttons]);
  });
}
canvas.addEventListener('contextmenu', ev => { if (isLive()) ev.preventDefault(); });

// The buttons of a game pad, as the Windows app has them. Those with a number are keys.
const usual = ['a', 'b', 'a', 'b', 0x02, 0x03, 0x63, 0x1D, 0x01, 0x35, null, null, 'up', 'down', 'left', 'right'];
const unusual = ['a', 'b', 'a', 'b', 0x02, 0x03, 0x01, 0x35];
function padHolds(pad) {
  const names = pad.mapping === 'standard' ? usual : unusual;
  const now = new Set();
  pad.buttons.forEach((button, at) => { if (button.pressed && names[at]) now.add(names[at]); });
  const [x = 0, y = 0] = pad.axes, far = Math.hypot(x, y);
  if (far >= 0.5) {
    if (Math.abs(x) > far * Math.sin(Math.PI / 8)) now.add(x < 0 ? 'left' : 'right');
    if (Math.abs(y) > far * Math.sin(Math.PI / 8)) now.add(y < 0 ? 'up' : 'down');
  }
  return now;
}
const padsBefore = [new Set(), new Set()];
function readPads() {
  requestAnimationFrame(readPads);
  const here = [...(navigator.getGamepads ? navigator.getGamepads() : [])].filter(Boolean).slice(0, 2);
  const heard = isLive() && document.hasFocus();
  together = new Set();
  padsBefore.forEach((before, port) => {
    const now = here[port] ? padHolds(here[port]) : new Set();
    padsBefore[port] = now;
    // What was down before anybody heard it is not pressed now.
    for (const what of before) if (!now.has(what)) goesUp(`pad${port}/${what}`);
    if (!heard) return;
    for (const what of now) {
      if (before.has(what)) continue;
      const key = typeof what === 'number' ? what : document.getElementById('padIsKeys').checked && insteadOf[what];
      goesDown(`pad${port}/${what}`, key ? {key} : {port, name: what});
    }
  });
  const changed = together;
  together = null;
  changed.forEach(tellStick);
}
requestAnimationFrame(readPads);

function setHands() {
  letGo();
  for (const id of ['stickIsKeys', 'padIsKeys']) localStorage.setItem(id, document.getElementById(id).checked);
}
for (const id of ['stickIsKeys', 'padIsKeys']) document.getElementById(id).checked = localStorage.getItem(id) === 'true';
for (const [name, key] of others) {
  const button = document.createElement('button');
  button.className = 'sec';
  button.textContent = name;
  const up = () => goesUp('button ' + name);
  // The screen keeps the keyboard.
  button.addEventListener('pointerdown', ev => { ev.preventDefault(); goesDown('button ' + name, {key}); });
  for (const what of ['pointerup', 'pointerleave', 'pointercancel']) button.addEventListener(what, up);
  document.getElementById('otherKeys').append(button);
}

const pause = ms => new Promise(done => setTimeout(done, ms));
const seen = () => !document.hidden ? Promise.resolve() :
  new Promise(done => document.addEventListener('visibilitychange', done, {once: true}));

// Waits for changes and shows them, as long as somebody looks at the page.
async function follow() {
  for (let after = 0;;) {
    await seen();
    if (document.hidden) continue;
    try {
      const res = await api(`/api/events?after=${after}`);
      if (res.status === 403) return;
      if (!res.ok) throw new Error(res.status);
      const {now, changed} = await res.json();
      const did = topic => changed.includes(topic);
      if (did('vms') || did('jobs')) await refreshHub();
      if (did('vms')) await refreshVms();
      if (did('software')) await refreshSoftware();
      if (did('recordings') || did('vms')) await refreshTapes();
      if (did('services')) await refreshServices();
      if (did('vms') || did('screens')) await showScreen();
      if (did('audit')) await refreshAudit();
      after = now;
      document.getElementById('noHub').hidden = true;
      await pause(150);
    } catch (_) {
      document.getElementById('noHub').hidden = false;
      await pause(3000);
    }
  }
}
// A program that runs changes its screen all the time.
setInterval(() => {
  const vm = vms.find(v => v.vm_id === document.getElementById('vmSelect').value);
  if (vm && vm.busy_with && !vm.live && !document.hidden) showScreen().catch(() => {});
}, 1000);

async function quickRun() {
  const vm = document.getElementById('vmSelect').value;
  const path = document.getElementById('quickProg').value;
  const res = await (await api('/api/call', {
    method: 'POST', headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({service_id: 'vm.app.run', arguments: {vm, path, max_frames: 60}})
  })).json();
  document.getElementById('svcOutput').textContent = JSON.stringify(res, null, 2);
  await showScreen();
}

async function quickFrames(frames) {
  const vm = document.getElementById('vmSelect').value;
  const res = await (await api('/api/call', {
    method: 'POST', headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({service_id: 'vm.run_frames', arguments: {vm, frames}})
  })).json();
  document.getElementById('svcOutput').textContent = JSON.stringify(res, null, 2);
  await showScreen();
}

let shownForm = null;
function chosenService() {
  const key = document.getElementById('svcSelect').value;
  return services.find(s => `${s.service_id}@${s.version}` === key);
}
async function renderForm() {
  const s = chosenService();
  if (!s) return;
  shownForm = `${s.service_id}@${s.version}`;
  const desc = await (await api(`/api/describe/${encodeURIComponent(s.service_id)}/${encodeURIComponent(s.version)}`)).json();
  const schema = (desc.contract && desc.contract.input_schema) || {};
  currentSchema = schema.properties || {};
  currentRequired = schema.required || [];
  const form = document.getElementById('svcForm');
  form.innerHTML = Object.entries(currentSchema).map(([k, rule]) => {
    const def = k === 'vm' ? (document.getElementById('vmSelect').value || 'vm-a') : '';
    const name = esc(k);
    const must = currentRequired.includes(k);
    const label = must ? `${name} *` : name;
    const title = esc(rule.description || '');
    const values = Array.isArray(rule.enum) ? rule.enum : rule.type === 'boolean' ? [true, false] : null;
    if (values) {
      // Nothing chosen is nothing sent, so that the default of the service holds.
      const opts = (must ? '' : '<option value="">(default)</option>') +
        values.map(v => `<option value="${esc(JSON.stringify(v))}">${esc(v)}</option>`).join('');
      return `<label title="${title}">${label}: <select name="${name}" data-json="1">${opts}</select></label>`;
    }
    const ph = esc((rule.type === 'object' || rule.type === 'array') ? 'JSON' : (rule.type || 'value'));
    return `<label title="${title}">${label} (${ph}): <input name="${name}" value="${esc(def)}" placeholder="${ph}"></label>`;
  }).join('') + '<button type="submit">Execute Service</button>';
}

async function submitService(ev) {
  ev.preventDefault();
  const s = chosenService();
  const data = {};
  for (const el of ev.target.elements) {
    if (!el.name) continue;
    const rule = currentSchema[el.name] || {};
    if (el.value === '') continue;
    if (el.dataset.json) {
      data[el.name] = JSON.parse(el.value);
    } else if (rule.type === 'integer' || rule.type === 'number') {
      // What is no number goes as it is, for the hub to refuse it by name.
      const number = Number(el.value);
      data[el.name] = Number.isNaN(number) ? el.value : number;
    } else if (rule.type === 'object' || rule.type === 'array' || !rule.type) {
      try { data[el.name] = JSON.parse(el.value); } catch (_) { data[el.name] = el.value; }
    } else {
      data[el.name] = el.value;
    }
  }
  if (s.service_id === 'env.vm.destroy' && vms.some(v => v.vm_id === data.vm_id && v.software)
    && !confirm(lost(data.vm_id))) return;
  const allow_trial = document.getElementById('allowTrial').checked;
  const res = await (await api('/api/call', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({service_id: s.service_id, version: s.version, allow_trial, arguments: data})
  })).json();
  document.getElementById('svcOutput').textContent = JSON.stringify(res, null, 2);
}

async function vmAction(svc) {
  try {
    await call(svc, {vm_id: document.getElementById('vmSelect').value});
  } catch (e) {
    said(e.message);
  }
}

// What is shown for approval, `''` when what was shown is gone.
let reviewed = null;
async function loadReview() {
  const val = document.getElementById('trialSelect').value;
  if (!val) {
    const others = document.getElementById('trialSelect').options.length;
    reviewed = others ? '' : null;
    put('reviewMeta', others
      ? '(the one shown here is no Trial any more)' : '(no Trial macros pending)');
    put('reviewDiff', '');
    return;
  }
  const [sid, ver] = val.split('@');
  const rev = await (await api(`/api/review/${encodeURIComponent(sid)}/${encodeURIComponent(ver)}`)).json();
  if (document.getElementById('trialSelect').value !== val) return;
  put('reviewMeta', JSON.stringify({
    previous_published_version: rev.previous_published_version,
    test_report: rev.test_report
  }, null, 2));
  put('reviewDiff', rev.diff || rev.source || '');
  reviewed = val;
}

async function approveTrial() {
  const val = document.getElementById('trialSelect').value;
  // Only what is on the screen.
  if (!val || val !== reviewed) return;
  const [service_id, version] = val.split('@');
  const res = await (await api('/api/approve', {
    method: 'POST', headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({
      service_id, version,
      approved_by: document.getElementById('approvedBy').value,
      note: document.getElementById('approveNote').value
    })
  })).json();
  document.getElementById('approveResult').textContent = JSON.stringify(res, null, 2);
}

async function refreshAudit() {
  const res = await (await api('/api/audit')).json();
  const lines = (res.entries || []).map(e =>
    `#${e.seq} [${e.correlation_id}] ${e.actor.kind}:${e.actor.id} -> ${e.event} ${e.service_id || ''} (${e.outcome})`
  );
  put('auditLog', lines.join('\n') || '(no audit entries yet)');
}

follow();
</script>
</body>
</html>
"#;

pub struct Server {
    listener: TcpListener,
    state: Arc<State>,
}

struct State {
    hub: Arc<Hub>,
    guard: Guard,
    calls: Calls,
    over: AtomicBool,
    /// Requests that are not answered yet.
    open: AtomicUsize,
    /// Those of clients that only wait for changes. A client finds or starts the
    /// next hub by itself, so for them this one need not stay.
    listeners: AtomicUsize,
    /// When the last other one began or ended.
    last: Mutex<Instant>,
}

impl Server {
    pub fn bind(hub: &Arc<Hub>, port: u16, for_clients: bool) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("bind 127.0.0.1:{port}: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let guard = Guard {
            client: for_clients.then(new_token),
            operator: new_token(),
            port,
        };
        let state = State {
            hub: Arc::clone(hub),
            guard,
            calls: Calls::default(),
            over: AtomicBool::new(false),
            open: AtomicUsize::new(0),
            listeners: AtomicUsize::new(0),
            last: Mutex::new(Instant::now()),
        };
        Ok(Self {
            listener,
            state: Arc::new(state),
        })
    }

    pub fn port(&self) -> u16 {
        self.state.guard.port
    }

    pub fn operator_token(&self) -> &str {
        &self.state.guard.operator
    }

    pub fn client_token(&self) -> Option<&str> {
        self.state.guard.client.as_deref()
    }

    /// Answers until it is told to end, or nobody needed it for `idle`.
    pub fn serve(&self, idle: Option<Duration>) {
        if let Some(idle) = idle {
            let state = Arc::clone(&self.state);
            thread::spawn(move || {
                while !state.is_unused(idle) {
                    thread::sleep((idle / 4).min(Duration::from_secs(5)));
                }
                state.end();
            });
        }
        for (stream, req_seq) in self.listener.incoming().zip(1u64..) {
            if self.state.over.load(Ordering::SeqCst) {
                break;
            }
            // One client that hung up too early is no reason to end.
            let Ok(mut stream) = stream else { continue };
            if self.state.open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                let body = r#"{"error":"too many requests at one time"}"#;
                write_response(&mut stream, 503, "application/json", body);
                continue;
            }
            let open = Open::new(&self.state);
            thread::spawn(move || {
                if handle_connection(&open, &mut stream, req_seq) {
                    open.state.end();
                }
            });
        }
    }
}

impl State {
    fn is_unused(&self, idle: Duration) -> bool {
        self.open.load(Ordering::SeqCst) == self.listeners.load(Ordering::SeqCst)
            && lock(&self.last).elapsed() >= idle
            && self.hub.is_idle()
    }

    fn end(&self) {
        self.over.store(true, Ordering::SeqCst);
        // For the listener to look.
        let _ = TcpStream::connect(("127.0.0.1", self.guard.port));
    }
}

/// A request that is not answered yet.
struct Open {
    state: Arc<State>,
    listens: Cell<bool>,
}

impl Open {
    fn new(state: &Arc<State>) -> Self {
        state.open.fetch_add(1, Ordering::SeqCst);
        Self {
            state: Arc::clone(state),
            listens: Cell::new(false),
        }
    }

    fn begins(&self, listens: bool) {
        self.listens.set(listens);
        if listens {
            self.state.listeners.fetch_add(1, Ordering::SeqCst);
        } else {
            *lock(&self.state.last) = Instant::now();
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if self.listens.get() {
            self.state.listeners.fetch_sub(1, Ordering::SeqCst);
        } else {
            *lock(&self.state.last) = Instant::now();
        }
        self.state.open.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Who may use the server. That it listens on the loopback only is not enough:
/// each site that is open in a browser of this computer can send requests to it.
struct Guard {
    client: Option<String>,
    operator: String,
    port: u16,
}

/// The headers that say where a request comes from.
#[derive(Default)]
struct Sender {
    host: Option<String>,
    origin: Option<String>,
    token: Option<String>,
}

/// A token that nobody can guess, not even who knows another one. The keys of a
/// `RandomState`, 128 bits, come from the random numbers of the operating system
/// once for each thread, so each token has a thread of its own.
fn new_token() -> String {
    let make = || {
        (0..4)
            .map(|part: u64| format!("{:016x}", RandomState::new().hash_one(part)))
            .collect()
    };
    thread::spawn(make).join().expect("a token")
}

impl Guard {
    /// Why a request is not answered, if it is not.
    fn refusal(&self, path: &str, sender: &Sender) -> Option<&'static str> {
        // A site can give its own name the address 127.0.0.1, but the name stays.
        let ours = |host: &str| {
            host == format!("127.0.0.1:{}", self.port) || host == format!("localhost:{}", self.port)
        };
        if !sender.host.as_deref().is_some_and(ours) {
            return Some("this server answers only as 127.0.0.1 or localhost");
        }
        if let Some(origin) = &sender.origin {
            if !origin.strip_prefix("http://").is_some_and(ours) {
                return Some("requests from other sites are refused");
            }
        }
        // The page itself has nothing secret in it, and tells how to get the token.
        if path == "/" {
            return None;
        }
        let Some(token) = &sender.token else {
            return Some(WRONG_TOKEN);
        };
        if *token == self.operator {
            return None;
        }
        if self.client.as_ref() != Some(token) {
            return Some(WRONG_TOKEN);
        }
        // Who asks is known by the token, whatever the request says.
        if !FOR_CLIENTS.contains(&path) {
            return Some("only a person can do this, with the token of `xnr-hub ui`");
        }
        None
    }
}

fn handle_connection(open: &Open, stream: &mut TcpStream, req_seq: u64) -> bool {
    let state = &open.state;
    let (hub, guard) = (&state.hub, &state.guard);
    let _ = stream.set_read_timeout(Some(READ_LIMIT));
    let Ok(input) = stream.try_clone() else {
        return false;
    };
    let mut reader = BufReader::new(input.take(MAX_HEAD));
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
        return false;
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    let mut content_len = 0u64;
    let mut sender = Sender::default();
    loop {
        let mut hdr = String::new();
        if reader.read_line(&mut hdr).unwrap_or(0) == 0 || hdr == "\r\n" || hdr == "\n" {
            break;
        }
        if let Some((k, v)) = hdr.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(u64::MAX);
            } else if k.eq_ignore_ascii_case("host") {
                sender.host = Some(v.trim().to_ascii_lowercase());
            } else if k.eq_ignore_ascii_case("origin") {
                sender.origin = Some(v.trim().to_ascii_lowercase());
            } else if k.eq_ignore_ascii_case("x-xnr-token") {
                sender.token = Some(v.trim().to_string());
            }
        }
    }

    let refusal = if let Some(why) = guard.refusal(path, &sender) {
        Some((403, why.to_string()))
    } else if content_len > MAX_BODY {
        Some((413, format!("the request is larger than {MAX_BODY} bytes")))
    } else {
        None
    };
    if let Some((status, why)) = refusal {
        // Who still sends when the connection is closed never sees the answer.
        // A part of it is here already, and to wait for that again takes long.
        let left = content_len.saturating_sub(reader.buffer().len() as u64);
        reader.get_mut().set_limit(left.min(MAX_IGNORED));
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
        let body = json!({"error": why}).to_string();
        write_response(stream, status, "application/json", &body);
        return false;
    }

    reader.get_mut().set_limit(content_len);
    let mut body_bytes = vec![0u8; content_len as usize];
    if reader.read_exact(&mut body_bytes).is_err() {
        write_response(
            stream,
            400,
            "application/json",
            r#"{"error":"incomplete body"}"#,
        );
        return false;
    }

    let by_client = sender.token.is_some() && sender.token == guard.client;
    open.begins(by_client && path == "/api/events");

    let human = |what: &str| {
        let corr = CorrelationId::new(format!("{what}-{req_seq}")).unwrap();
        Caller::new(AuditActorKind::HumanGui, "human-gui", corr)
    };
    match (method, path) {
        ("GET", "/") => {
            write_response(stream, 200, "text/html; charset=utf-8", INDEX_HTML);
        }
        ("GET", "/api/hub") => {
            let (vms, jobs) = hub.running();
            let body = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "pid": std::process::id(),
                "port": guard.port,
                "running_vms": vms,
                "jobs_under_way": jobs,
            });
            write_response(stream, 200, "application/json", &body.to_string());
        }
        ("GET", "/api/tools") => {
            let body = json!({"tools": mcp::all_tools(hub)});
            write_response(stream, 200, "application/json", &body.to_string());
        }
        ("POST", "/api/tool") => {
            let asked: Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
            // Neither has the rights of a person, so they may say which they are.
            let (kind, id) = match asked["as"].as_str() {
                Some("cli") => (AuditActorKind::Client, "cli"),
                _ => (AuditActorKind::Mcp, "mcp-stdio"),
            };
            let corr = asked["correlation_id"].as_str().unwrap_or_default();
            let corr = CorrelationId::new(corr)
                .unwrap_or_else(|_| CorrelationId::new(format!("client-{req_seq}")).unwrap());
            let key = asked["key"]
                .as_str()
                .map_or_else(|| format!("request {req_seq}"), str::to_string);
            let name = asked["name"].as_str().unwrap_or_default();
            let arguments = match &asked["arguments"] {
                Value::Null => json!({}),
                given => given.clone(),
            };
            let caller = Caller::new(kind, id, corr);
            match state.calls.run(hub, &caller, &key, name, arguments) {
                Ok(result) => {
                    let body = json!({"result": result}).to_string();
                    write_response(stream, 200, "application/json", &body);
                }
                Err(why) => {
                    let body = json!({"error": why}).to_string();
                    write_response(stream, 400, "application/json", &body);
                }
            }
        }
        ("POST", "/api/tool/cancel") => {
            let asked: Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
            let key = asked["key"].as_str().unwrap_or_default();
            let found = state.calls.cancel(key, "the MCP client");
            let body = json!({"found": found}).to_string();
            write_response(stream, 200, "application/json", &body);
        }
        ("POST", "/api/disable") => {
            let asked: Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
            let (status, body) = match hub.handle_macro_disable(&human("ui").actor, asked) {
                Ok(body) => (200, body),
                Err(why) => (400, json!({"error": why})),
            };
            write_response(stream, status, "application/json", &body.to_string());
        }
        ("GET", "/api/vms") => {
            let (status, body) = reply(hub.watch_vms(), 403);
            write_response(stream, status, "application/json", &body);
        }
        ("GET", p) if p.starts_with("/api/live/") => {
            match hub.watch_live(&p["/api/live/".len()..]) {
                Ok(viewer) => show_live(state, stream, viewer),
                Err(why) => {
                    let body = json!({"error": why}).to_string();
                    write_response(stream, 400, "application/json", &body);
                }
            }
        }
        ("POST", p) if p.starts_with("/api/live/") => {
            let asked: Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
            let done = match p["/api/live/".len()..].split_once('/') {
                Some((vm, "start")) => hub.start_live(&human("ui-live"), vm, &asked),
                Some((vm, "pause")) => hub.pause_live(&human("ui-live"), vm),
                Some((vm, "input")) => hub.act_live(vm, &asked),
                _ => Err("no such way to play".into()),
            };
            let (status, body) = reply(done, 400);
            write_response(stream, status, "application/json", &body);
        }
        ("GET", "/api/software") => {
            let (status, body) = reply(hub.watch_software(), 403);
            write_response(stream, status, "application/json", &body);
        }
        ("POST", "/api/software/add" | "/api/software/remove") => {
            let asked: Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
            let actor = human("ui").actor;
            let done = if path == "/api/software/add" {
                hub.add_software(&actor, &asked)
            } else {
                hub.remove_software(&actor, &asked)
            };
            let (status, body) = reply(done, 400);
            write_response(stream, status, "application/json", &body);
        }
        ("GET", "/api/recordings") => {
            let (status, body) = reply(hub.watch_recordings(), 403);
            write_response(stream, status, "application/json", &body);
        }
        ("POST", p) if p.starts_with("/api/recordings/") => {
            let asked: Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
            let what = &p["/api/recordings/".len()..];
            let caller = human("ui-recording");
            // To read is to ask by name too, which may have any letter in it.
            let done = match what {
                "events" => {
                    let name = asked["name"].as_str().unwrap_or_default();
                    hub.read_recording(name).map(|text| json!({"events": text}))
                }
                _ => hub.change_recordings(&caller, what, &asked),
            };
            let (status, body) = reply(done, 400);
            write_response(stream, status, "application/json", &body);
        }
        ("GET", p) if p.starts_with("/api/view/") => {
            let vm = &p["/api/view/".len()..];
            let picture = query != "text";
            let (status, body) = reply(hub.watch_screen(&human("ui-view"), vm, picture), 400);
            write_response(stream, status, "application/json", &body);
        }
        ("GET", "/api/events") => {
            let (after, topics) = wanted_events(query);
            let (now, changed) = hub.events().wait(after, &topics, EVENT_WAIT);
            let changed: Vec<&str> = changed.into_iter().map(Topic::name).collect();
            let body = json!({"now": now, "changed": changed}).to_string();
            write_response(stream, 200, "application/json", &body);
        }
        ("GET", p) if p.starts_with("/api/screen/") => {
            let vm = &p["/api/screen/".len()..];
            let caller = human("ui-scr");
            let cap_sid = ServiceId::new("vm.screen.capture").unwrap();
            let cons_sid = ServiceId::new("vm.console.read").unwrap();
            let cap = hub.call_service(&caller, Call::new(&cap_sid, json!({"vm": vm})));
            let cons = hub.call_service(&caller, Call::new(&cons_sid, json!({"vm": vm})));
            match cap {
                Ok(mut val) => {
                    if let (Some(map), Ok(c)) = (val.as_object_mut(), cons) {
                        map.insert("console".into(), c["text"].clone());
                    }
                    write_response(stream, 200, "application/json", &val.to_string());
                }
                Err(e) => write_response(
                    stream,
                    200,
                    "application/json",
                    &json!({"error": e}).to_string(),
                ),
            }
        }
        ("GET", "/api/audit") => {
            let val = hub.recent_audit_lines(40);
            write_response(stream, 200, "application/json", &val.to_string());
        }
        ("GET", "/api/services") => {
            let val = hub.search(None, None);
            write_response(stream, 200, "application/json", &val.to_string());
        }
        ("GET", p) if p.starts_with("/api/describe/") => {
            let rest = &p["/api/describe/".len()..];
            let mut segs = rest.split('/');
            let (Some(sid), Some(ver)) = (segs.next(), segs.next()) else {
                write_response(stream, 400, "application/json", r#"{"error":"bad path"}"#);
                return false;
            };
            match (ServiceId::new(sid), SemVer::parse(ver)) {
                (Ok(sid), Ok(ver)) => match hub.describe(&sid, Some(ver)) {
                    Ok(v) => write_response(stream, 200, "application/json", &v.to_string()),
                    Err(e) => write_response(
                        stream,
                        404,
                        "application/json",
                        &json!({"error": e}).to_string(),
                    ),
                },
                _ => write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"invalid id/version"}"#,
                ),
            }
        }
        ("GET", p) if p.starts_with("/api/review/") => {
            let rest = &p["/api/review/".len()..];
            let mut segs = rest.split('/');
            let (Some(sid), Some(ver)) = (segs.next(), segs.next()) else {
                write_response(stream, 400, "application/json", r#"{"error":"bad path"}"#);
                return false;
            };
            match (ServiceId::new(sid), SemVer::parse(ver)) {
                (Ok(sid), Ok(ver)) => match hub.review_bundle(&sid, ver) {
                    Ok(v) => write_response(stream, 200, "application/json", &v.to_string()),
                    Err(e) => write_response(
                        stream,
                        404,
                        "application/json",
                        &json!({"error": e}).to_string(),
                    ),
                },
                _ => write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"invalid id/version"}"#,
                ),
            }
        }
        ("POST", "/api/call") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body_bytes) else {
                write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"invalid JSON"}"#,
                );
                return false;
            };
            let Some(sid_raw) = payload["service_id"].as_str() else {
                write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"missing service_id"}"#,
                );
                return false;
            };
            let Ok(sid) = ServiceId::new(sid_raw) else {
                write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"invalid service_id"}"#,
                );
                return false;
            };
            let ver = payload["version"]
                .as_str()
                .and_then(|s| SemVer::parse(s).ok());
            let allow_trial = payload["allow_trial"] == Value::Bool(true);
            let args = payload
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let call = Call {
                service_id: &sid,
                version: ver,
                allow_trial,
                detach: payload["detach"] == Value::Bool(true),
                arguments: args,
            };
            match hub.call_service(&human("ui"), call) {
                Ok(v) => write_response(stream, 200, "application/json", &v.to_string()),
                Err(e) => write_response(
                    stream,
                    400,
                    "application/json",
                    &json!({"error": e}).to_string(),
                ),
            }
        }
        ("POST", "/api/approve") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body_bytes) else {
                write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"invalid JSON"}"#,
                );
                return false;
            };
            let (Some(sid_raw), Some(ver_raw)) =
                (payload["service_id"].as_str(), payload["version"].as_str())
            else {
                write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"missing service_id/version"}"#,
                );
                return false;
            };
            let approved_by = payload["approved_by"]
                .as_str()
                .unwrap_or("gui-operator")
                .to_string();
            let note = payload["note"].as_str().unwrap_or("").to_string();
            match (ServiceId::new(sid_raw), SemVer::parse(ver_raw)) {
                (Ok(sid), Ok(ver)) => match hub.approve_published(&sid, ver, approved_by, note) {
                    Ok(v) => write_response(stream, 200, "application/json", &v.to_string()),
                    Err(e) => write_response(
                        stream,
                        400,
                        "application/json",
                        &json!({"error": e}).to_string(),
                    ),
                },
                _ => write_response(
                    stream,
                    400,
                    "application/json",
                    r#"{"error":"invalid id/version"}"#,
                ),
            }
        }
        ("GET", "/api/trials") => {
            let val = hub.search(None, Some(LifecycleState::Trial));
            write_response(stream, 200, "application/json", &val.to_string());
        }
        ("POST", "/api/shutdown") => {
            let asked: Value = serde_json::from_slice(&body_bytes).unwrap_or_default();
            let done = hub.may_end(asked["force"] == true);
            let ends = done.is_ok();
            let (status, body) = reply(done.map(|()| json!({"shutdown": true})), 400);
            write_response(stream, status, "application/json", &body);
            return ends;
        }
        _ => {
            write_response(stream, 404, "application/json", r#"{"error":"not found"}"#);
        }
    }
    false
}

fn reply(result: Result<Value, String>, refused: u16) -> (u16, String) {
    match result {
        Ok(body) => (200, body.to_string()),
        Err(why) => (refused, json!({"error": why}).to_string()),
    }
}

/// `after=N&topics=a,b`: what changed after that moment, of these or else of all.
fn wanted_events(query: &str) -> (u64, Vec<Topic>) {
    let field = |name: &str| {
        let mut fields = query.split('&').filter_map(|field| field.split_once('='));
        fields.find(|(key, _)| *key == name).map(|(_, value)| value)
    };
    let after = field("after").and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut topics = Topic::ALL.to_vec();
    if let Some(names) = field("topics") {
        topics.retain(|topic| names.split(',').any(|name| name == topic.name()));
    }
    (after, topics)
}

/// Sends messages of `xnr play` until who looks on, the machine or the hub is gone:
/// `XNRP` is a picture, and `XNRT` says in JSON how things are.
fn show_live(state: &State, stream: &mut TcpStream, mut viewer: Viewer) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(STUCK));
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    let mut written = stream.write_all(head.as_bytes());
    // Something is written now and then in any case, to see that somebody reads.
    while written.is_ok() && !state.over.load(Ordering::SeqCst) {
        let Some(seen) = viewer.next(SIGN_OF_LIFE) else {
            break;
        };
        let status = seen.status.map(|text| {
            let mut message = b"XNRT\0\0\0\0\0\0\0\0".to_vec();
            message.extend((text.len() as u32).to_le_bytes());
            message.extend(text.as_bytes());
            message
        });
        if let Some(status) = status {
            written = stream.write_all(&status);
        }
        for sound in seen.sound {
            written = written.and_then(|()| stream.write_all(&sound));
        }
        if let (Ok(()), Some(picture)) = (&written, seen.picture) {
            written = stream.write_all(&picture);
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn write_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Content Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: frame-ancestors 'none'\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}
