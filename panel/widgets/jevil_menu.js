// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
// Jevil Deck: the left edge and the deck's own settings.
// Left edge: slide up/down along it to set the PC's master volume; swipe in from it to open the quick panel, whose
// tiles the user picks. Customize (in the quick panel) edits pages, widgets, gestures, night mode and the tiles, then
// saves the whole config to the PC through the console (window.Jevil.saveConfig); the PC answers with a new version
// and every screen reloads it.
import { API, PANEL_HEADERS, D, applyState, cfg, api, h, haptic, icon, labelled, toast, loadConfig, loadWork, rulesPaused, toggleRulesPause } from '../main.js';
import { W } from '../registry.js';
import { TOOL } from './jevil_ai.js';
import { openView, closeView, viewOpen } from './jevil_view.js';

const J = () => window.Jevil;
// A POST to the hub that fails with the hub's own words: "PC unreachable" only when it really can't be reached.
async function call(path) {
  const ctl = new AbortController();
  const t = setTimeout(() => ctl.abort(), 4000);
  let r;
  try { r = await fetch(API + path, { method: 'POST', cache: 'no-store', headers: PANEL_HEADERS, signal: ctl.signal }); }
  catch (_) { throw new Error('PC unreachable'); }
  finally { clearTimeout(t); }
  const body = await r.text();
  let j = null;
  try { j = JSON.parse(body); } catch (_) {}
  if (!r.ok || j?.ok === false) throw new Error(j?.error || j?.message || body.trim().slice(0, 120) || 'The PC said no (' + r.status + ')');
  return j;
}
const post = (p) => call(p).catch((e) => toast(e.message, 'err'));

// ------------------------------------------------------------ actions catalogue
// One list for every quick tile, sensor gesture and the edge double tap.
//   kind: toggle (stays open, shows on/off) · switch (stays open, one of several) · once (does it, closes)
//         open (opens a screen) · danger (hold to confirm). section: where its tile goes (none = no tile).
//   phone: the console app runs it too (console_activity.act has a case), so a gesture works while the page sleeps.
const mic = () => D.state?.phoneMic;
const ctx = () => D.state?.jevil?.context || {};
const held = () => rulesPaused && rulesPaused > Date.now();
const setMic = (r) => { if (r?.mic && D.state) applyState({ ...D.state, phoneMic: r.mic }); };
const key = (n) => ({ icon: 'F' + n, name: 'Press F' + n, kind: 'once', section: 'keys', phone: true, run: () => call('/jevil/key?k=f' + n) });
const ACTIONS = {
  mic: { icon: 'mic', name: 'Desk mic', kind: 'toggle', section: 'sound', phone: true,
    state: () => (mic() ? { on: !mic().muted, text: mic().muted ? 'Muted' : 'Live', icon: mic().muted ? 'mic-off' : 'mic' } : { on: false, text: 'No PC' }),
    run: () => call('/phone-mic/mute?muted=' + !mic()?.muted).then(setMic) },
  output: { icon: 'volume-2', name: 'Audio out', kind: 'switch', section: 'sound', wide: true,
    options: [['auto', 'Auto'], ['headset', 'Headset'], ['tv', 'TV']],
    state: () => ({ value: ctx().outputForced || 'auto', disabled: ctx().headset ? [] : ['headset'] }),
    run: (to) => call('/jevil/output?to=' + to) },
  playPause: { icon: 'play', name: 'Play / pause', kind: 'once', section: 'sound', phone: true, run: () => call('/media/playpause') },
  next: { icon: 'skip-forward', name: 'Next track', kind: 'once', section: 'sound', phone: true, run: () => call('/media/next') },
  prev: { icon: 'skip-back', name: 'Previous track', kind: 'once', section: 'sound', phone: true, run: () => call('/media/prev') },
  view: { icon: 'image', name: 'Watch PC', kind: 'open', section: 'deck', run: () => openView() },
  sleep: { icon: 'moon', name: 'Screen off', kind: 'open', section: 'deck', phone: true, run: () => (J() ? J().screenOff() : Promise.reject(new Error('Only on the deck'))) },
  pauseRules: { icon: 'timer', name: 'Stay on page', kind: 'toggle', section: 'deck', phone: true,
    state: () => ({ on: held(), text: held() ? Math.ceil((rulesPaused - Date.now()) / 60000) + ' min left' : 'Off' }),
    run: () => toggleRulesPause() },
  nextPage: { icon: 'arrow-right', name: 'Next page', kind: 'once', section: 'deck', phone: true, run: () => window.jevilPage?.(1) },
  prevPage: { icon: 'arrow-left', name: 'Previous page', kind: 'once', section: 'deck', phone: true, run: () => window.jevilPage?.(-1) },
  phoneSettings: { icon: 'settings', name: 'Phone settings', kind: 'open', section: 'deck', phone: true, run: () => (J() ? J().phoneSettings() : Promise.reject(new Error('Only on the deck'))) },
  lock: { icon: 'lock', name: 'Lock', kind: 'danger', section: 'pc', phone: true, done: 'PC locked', hint: 'Hold to lock', run: () => call('/jevil/pc?do=lock') },
  monitorOff: { icon: 'monitor', name: 'Monitors off', kind: 'danger', section: 'pc', phone: true, done: 'Monitors off', hint: 'Hold to switch the monitors off', run: () => call('/jevil/pc?do=monitorOff') },
  // NVIDIA App instant replay's default "save the last minutes" hotkey; needs Instant Replay switched on
  clip: { icon: 'clapperboard', name: 'Save clip', kind: 'once', section: 'pc', phone: true, done: 'Clip saved', run: () => call('/jevil/type?k=alt%2Bf10') },
  customize: { icon: 'pen', name: 'Customize', kind: 'open', phone: true, run: () => openSettings() },
  ...Object.fromEntries(Array.from({ length: 12 }, (_, i) => ['key:f' + (13 + i), key(13 + i)])),
};
// sensor gestures only: the console app does these itself, no tile
// (the three outputs stay for gestures saved before they became one switch)
const PHONE_ONLY = { focus: 'Focus (mute, pause, screen off)', wake: 'Screen on', screen: 'Screen on / off', peek: 'Peek',
  outputAuto: 'Audio out: Auto', outputHeadset: 'Audio out: Headset', outputTv: 'Audio out: TV' };
const SECTIONS = [['sound', 'Sound'], ['deck', 'This deck'], ['pc', 'PC'], ['keys', 'Shortcuts']];
// tile ids saved before: the three output tiles are one switch now, Customize is the header button
const ALIAS = { outAuto: 'output', outHeadset: 'output', outTv: 'output', outputAuto: 'output', outputHeadset: 'output', outputTv: 'output', screenOff: 'sleep' };
const TILES = Object.fromEntries(Object.entries(ACTIONS).filter(([, a]) => a.section));
const norm = (list) => [...new Set(list.map((k) => ALIAS[k] || k))].filter((k) => TILES[k]);
const runAction = (k) => Promise.resolve(ACTIONS[k]?.run?.()).catch((e) => toast(e.message, 'err'));
const iconOf = (name) => (/^F\d+$/.test(name) ? h('span', 'jq-key', name) : icon(name));
// One catalogue action as a big button on any page (options.action).
W['action-button'] = {
  bare: true, needs: [],
  create(box, { o }) {
    const a = TILES[ALIAS[o.action] || o.action] || TILES.clip;
    const b = h('button', 'jx-action');
    b.append(h('span', 'jx-action-icon', iconOf(a.icon)), h('span', '', a.name));
    b.addEventListener('click', () => { haptic(); Promise.resolve(a.run()).then(() => a.done && toast(a.done, 'ok'), (e) => toast(e.message, 'err')); });
    box.append(b);
    return {};
  },
};
const DEFAULT_TILES = ['mic', 'output', 'view', 'sleep', 'pauseRules', 'lock', 'monitorOff'];
const jv = () => cfg.jevil || {};
const tiles = () => norm(jv().quick || DEFAULT_TILES);

// ------------------------------------------------------------ quick panel
const shade = h('div', 'jq-shade');
const panel = h('div', 'jq-panel');
panel.setAttribute('role', 'dialog');
panel.setAttribute('aria-modal', 'true');
panel.setAttribute('aria-label', 'Controls');
shade.append(panel);
shade.addEventListener('click', (e) => { if (e.target === shade) closeQuick(); });
let refresh = [], refreshTimer = 0;

// runs a tile's action with feedback: busy while it runs, the hub's error if it fails
async function fire(a, el, arg) {
  if (el.classList.contains('busy')) return;
  haptic();
  el.classList.add('busy');
  try {
    await a.run(arg);
    if (a.kind === 'once' || a.kind === 'danger') { closeQuick(); toast(a.done || 'Done', 'ok'); }
  } catch (e) { toast(e.message || 'Failed', 'err'); }
  finally { el.classList.remove('busy'); refresh.forEach((f) => f()); }
}

const HOLD_MS = 3000; // Lock / Monitors off: long enough that no stray touch can do it

function tileFor(k) {
  const a = TILES[k];
  if (a.kind === 'switch') {
    const box = h('div', 'jq-switch' + (a.wide ? ' wide' : ''));
    box.setAttribute('role', 'radiogroup');
    box.setAttribute('aria-label', a.name);
    const opts = a.options.map(([v, label]) => {
      const b = h('button', 'jq-opt', label);
      b.setAttribute('role', 'radio');
      b.addEventListener('click', () => fire(a, b, v));
      return [v, b];
    });
    box.append(h('div', 'jq-switch-name', iconOf(a.icon), h('span', '', a.name)), h('div', 'jq-opts', ...opts.map(([, b]) => b)));
    refresh.push(() => {
      const s = a.state();
      for (const [v, b] of opts) { b.classList.toggle('on', s.value === v); b.setAttribute('aria-checked', String(s.value === v)); b.disabled = s.disabled.includes(v); }
    });
    return box;
  }
  const b = h('button', 'jq-tile ' + a.kind);
  const ico = h('span', 'jq-icon', iconOf(a.icon));
  const sub = h('small', 'jq-sub');
  b.append(ico, h('span', 'jq-text', h('span', 'jq-name', a.name), sub));
  if (a.kind === 'toggle') {
    refresh.push(() => {
      const s = a.state();
      b.classList.toggle('on', s.on);
      b.setAttribute('aria-pressed', String(s.on));
      sub.textContent = s.text;
      if (s.icon) ico.replaceChildren(iconOf(s.icon));
    });
  }
  if (a.kind === 'danger') {
    // hold to confirm: a stray tap while closing the panel must not lock the PC
    sub.textContent = 'Hold';
    b.setAttribute('aria-description', 'hold to confirm');
    let timer = 0;
    const cancel = () => { clearTimeout(timer); timer = 0; b.classList.remove('holding'); };
    b.addEventListener('pointerdown', () => { b.classList.add('holding'); timer = setTimeout(() => { timer = 0; b.classList.remove('holding'); fire(a, b); }, HOLD_MS); });
    b.addEventListener('pointerup', () => { if (timer) { cancel(); toast(a.hint, 'warn'); } });
    b.addEventListener('pointerleave', cancel);
    b.addEventListener('pointercancel', cancel);
    b.addEventListener('contextmenu', (e) => e.preventDefault());
    return b;
  }
  b.addEventListener('click', () => {
    if (a.kind === 'open') { haptic(); closeQuick(); Promise.resolve(a.run()).catch((e) => toast(e.message, 'err')); return; }
    fire(a, b);
  });
  return b;
}

function openQuick() {
  refresh = [];
  const edit = h('button', 'jq-edit', icon('pen'));
  labelled(edit, 'Customize');
  edit.addEventListener('click', () => { haptic(); closeQuick(); openSettings(); });
  const list = tiles();
  const groups = SECTIONS.map(([id, name]) => [name, list.filter((k) => TILES[k].section === id)]).filter(([, ks]) => ks.length);
  panel.replaceChildren(h('div', 'jq-head', h('span', 'jq-title', 'Controls'), edit),
    ...groups.flatMap(([name, ks]) => [h('div', 'jq-section', name), ...ks.map(tileFor)]));
  refresh.forEach((f) => f());
  clearInterval(refreshTimer);
  refreshTimer = setInterval(() => refresh.forEach((f) => f()), 500); // the hub's state arrives every second
  shade.classList.add('show');
}
function closeQuick() { shade.classList.remove('show'); clearInterval(refreshTimer); }

// ------------------------------------------------------------ left edge
const edge = h('div', 'jx-ledge');
const vol = h('div', 'jx-vol');
const volFill = h('div', 'jx-vol-fill');
const volText = h('div', 'jx-vol-text');
vol.append(volFill, volText);
document.body.append(edge, vol, shade);
let g = null;
const showVol = (v) => { volFill.style.height = v + '%'; volText.textContent = v + '%'; vol.classList.add('show'); };
edge.addEventListener('pointerdown', (e) => {
  edge.setPointerCapture(e.pointerId);
  g = { x0: e.clientX, y0: e.clientY, mode: null, start: null, v: null, sent: 0 };
  api('/volume').then((a) => { if (g && a?.volume != null) g.start = a.volume; }).catch(() => {});
});
edge.addEventListener('pointermove', (e) => {
  if (!g) return;
  const dx = e.clientX - g.x0, dy = e.clientY - g.y0;
  if (!g.mode) {
    // the dominant axis decides: a swipe in that drifts a little up or down must not touch the PC's volume
    if (dx > 40 && dx > Math.abs(dy) * 1.5) { g.mode = 'quick'; haptic(); openQuick(); return; }
    if (Math.abs(dy) > 24 && Math.abs(dy) > Math.abs(dx) * 2) g.mode = 'vol';
    else return;
  }
  if (g.mode !== 'vol' || g.start == null) return;
  // the full height of the screen is 100 points; up is louder
  const v = Math.max(0, Math.min(100, Math.round(g.start - dy / window.innerHeight * 100)));
  if (v === g.v) return;
  if (v % 10 === 0) haptic();
  g.v = v;
  showVol(v);
  const now = Date.now();
  if (now - g.sent > 60) { g.sent = now; api('/volume?level=' + v, 'POST').catch(() => {}); }
});
let edgeTapAt = 0;
const lift = () => {
  // a tap with no slide: two within 350 ms run the edge's double-tap action (Customize › Gestures)
  if (g && !g.mode) {
    const now = Date.now();
    if (now - edgeTapAt < 350) { edgeTapAt = 0; const a = jv().edgeDoubleTap ?? 'mic'; if (a !== 'none') { haptic(); runAction(a); } }
    else edgeTapAt = now;
  }
  if (g?.mode === 'vol' && g.v != null) api('/volume?level=' + g.v, 'POST').catch(() => {});
  g = null;
  setTimeout(() => vol.classList.remove('show'), 600);
};
edge.addEventListener('pointerup', lift);
edge.addEventListener('pointercancel', () => { if (g) g.mode = 'cancel'; lift(); });

// ------------------------------------------------------------ settings
// Widgets the user can add, with the size they start at (a 12 x 6 grid).
const CATALOG = [
  ['jevil-mic', 'Comms (mic, output, deafen)', 6, 3],
  ['chart', 'CPU graph', 6, 3, { metrics: ['cpu'] }],
  ['chart', 'GPU graph', 6, 3, { metrics: ['gpu'] }],
  ['chart', 'Network graph', 6, 3, { metrics: ['down', 'up'] }],
  ['meters', 'Usage meters', 6, 3],
  ['gpu', 'GPU', 6, 6],
  ['audio-mixer', 'Audio mixer', 6, 6],
  ['media-remote', 'Media remote', 6, 3],
  ['media', 'Now playing', 12, 6],
  ['apps', 'App launcher', 7, 6],
  ['processes', 'Processes', 5, 6],
  ['topprocs', 'Top processes', 4, 3],
  ['clock', 'Clock', 4, 3],
  ['analog', 'Analog clock', 3, 3],
  ['worldclock', 'World clock', 4, 3],
  ['calendar', 'Calendar', 6, 4],
  ['timer', 'Timer', 4, 3],
  ['stopwatch', 'Stopwatch', 4, 3],
  ['pomodoro', 'Pomodoro', 4, 3],
  ['note', 'Note', 4, 3],
  ['checklist', 'Checklist', 4, 4],
  ['trackpad', 'Trackpad', 6, 4, { control: true }],
  ['ai-rail', 'AI limits rail', 12, 1],
  ['ai-live', 'AI live session', 7, 4],
  ['ai-today', 'AI today (tokens by hour)', 5, 4],
  ['ai-local', 'Local AI strip', 12, 1],
  ['ai-history', 'AI usage history', 12, 6],
  ['sys-hero', 'System at a glance', 12, 4],
  ['pc-windows', 'Open windows', 5, 3],
  ['sessions', 'Claude Code sessions', 6, 6],
  ['quotas', 'AI usage limits', 6, 3],
  ['jevil-ai', 'On the GPU (local AI)', 6, 3],
  ['volume', 'Volume', 3, 3],
  ['batteries', 'Batteries', 4, 3],
  ['steam', 'Steam', 6, 3],
  ['action-button', 'Save clip button', 4, 1, { action: 'clip' }],
].filter(([type]) => W[type]);
const NAMES = Object.fromEntries(CATALOG.map(([t, n, , , o]) => [t + (o ? JSON.stringify(o) : ''), n]));
const nameOf = (w) => NAMES[w.type + (w.options && Object.keys(w.options).length ? JSON.stringify(w.options) : '')] || NAMES[w.type] || w.type;

const GESTURES = [['faceDown', 'Face down'], ['knock', 'Double knock'], ['twist', 'Twist'], ['chop', 'Chop chop'], ['pickUp', 'Pick up']];
// what a sensor gesture can run: the actions the console app knows
const GESTURE_ACTIONS = [['none', 'Nothing'], ...Object.entries(ACTIONS).filter(([, a]) => a.phone).map(([k, a]) => [k, a.name]), ...Object.entries(PHONE_ONLY)];

let draft = null;
let tab = 'pages';
const ui = h('div', 'js-screen');
document.body.append(ui);

function openSettings() {
  draft = JSON.parse(JSON.stringify(cfg));
  draft.jevil ??= {};
  draft.jevil.gestures ??= {};
  draft.jevil.night ??= { auto: true, darkLux: 1, lightLux: 5, brightness: 0.05 };
  draft.jevil.quick = norm(draft.jevil.quick ?? DEFAULT_TILES);
  tab = 'pages';
  render();
  ui.classList.add('show');
}
const close = () => { ui.classList.remove('show'); draft = null; };

async function save() {
  if (!J()?.saveConfig) { toast('Saving works on the deck only', 'err'); return; }
  const code = J().saveConfig(JSON.stringify(draft));
  if (code === 200) { toast('Saved'); close(); loadConfig(); }
  else toast(code === 0 ? 'PC unreachable: not saved' : 'Not saved (' + code + ')', 'err');
}

const btn = (cls, text, fn) => { const b = h('button', cls, text); b.addEventListener('click', () => { haptic(); fn(); }); return b; };
const row = (...kids) => { const r = h('div', 'js-row'); r.append(...kids); return r; };
function select(options, value, onChange) {
  const s = h('select', 'js-select');
  for (const [k, n] of options) { const o = h('option', '', n); o.value = k; o.selected = k === value; s.append(o); }
  s.addEventListener('change', () => onChange(s.value));
  return s;
}
function toggle(on, onChange) {
  const b = h('button', 'js-toggle' + (on ? ' on' : ''), on ? 'On' : 'Off');
  b.addEventListener('click', () => { haptic(); on = !on; b.classList.toggle('on', on); b.textContent = on ? 'On' : 'Off'; onChange(on); });
  return b;
}
function stepper(value, step, min, max, fmt, onChange) {
  const v = h('span', 'js-val', fmt(value));
  const set = (d) => { value = Math.round(Math.max(min, Math.min(max, value + d)) * 1000) / 1000; v.textContent = fmt(value); onChange(value); };
  const r = h('span', 'js-step');
  r.append(btn('js-mini', '−', () => set(-step)), v, btn('js-mini', '+', () => set(step)));
  return r;
}

// Required by the licence's additional terms: every copy and fork keeps this credit visible.
function aboutTab(body) {
  body.append(
    h('div', 'js-row', h('b', '', 'Jevil Deck')),
    h('div', 'js-row', 'Jevil Deck by Jyoti Prakash Dutta (j4jevil)'),
    h('div', 'js-row', 'https://github.com/j4jevil/jevil-deck'),
    h('div', 'js-row', 'Free software under the GNU AGPL-3.0-or-later with attribution terms. See the LICENSE and NOTICE files.'));
}

function render() {
  const head = h('div', 'js-head');
  const tabs = h('div', 'js-tabs');
  for (const [k, n] of [['pages', 'Pages'], ['gestures', 'Gestures'], ['quick', 'Quick tiles'], ['night', 'Night'], ['theme', 'Theme'], ['claude', 'Claude Code'], ['ai', 'AI tools'], ['about', 'About']]) {
    tabs.append(btn('js-tab' + (tab === k ? ' on' : ''), n, () => { tab = k; render(); }));
  }
  head.append(tabs, btn('js-cancel', 'Cancel', close), btn('js-save', 'Save', save));
  const body = h('div', 'js-body');
  ({ pages: pagesTab, gestures: gesturesTab, quick: quickTab, night: nightTab, theme: themeTab, claude: claudeTab, ai: aiTab, about: aboutTab })[tab](body);
  ui.replaceChildren(head, body);
}

// a free w x h spot on the page's 12 x 6 grid, or null
function place(page, w, h2) {
  const used = (x, y) => page.widgets.some((o) => x < o.x + o.w && o.x < x + w && y < o.y + o.h && o.y < y + h2);
  for (let y = 0; y + h2 <= 6; y++) for (let x = 0; x + w <= 12; x++) if (!used(x, y)) return { x, y };
  return null;
}
function addWidget(page, [type, , w, hh, options]) {
  let at = place(page, w, hh);
  // no room at its size: try smaller, down to 3 x 2
  for (let ww = w, h2 = hh; !at && (ww > 3 || h2 > 2);) {
    if (ww > 3) ww--; else h2--;
    at = place(page, ww, h2);
    if (at) { w = ww; hh = h2; }
  }
  if (!at) { toast('No room on this page: remove a widget first', 'err'); return; }
  page.widgets.push({ id: page.id + '-' + type + '-' + Date.now().toString(36), appearance: null, options: options ? { ...options } : {}, type, ...at, w, h: hh });
  render();
}
const moveIn = (list, i, d) => { const j = i + d; if (j < 0 || j >= list.length) return; [list[i], list[j]] = [list[j], list[i]]; render(); };

// drag a tile to move it, drag its corner to resize; snaps to the 12 x 6 grid
function gridEditor(p) {
  const grid = h('div', 'js-grid');
  Object.assign(grid.style, { width: '60%' });
  const fits = (w, o) => o.x >= 0 && o.y >= 0 && o.w >= 2 && o.h >= 1 && o.x + o.w <= 12 && o.y + o.h <= 6 &&
    !p.widgets.some((q) => q !== w && o.x < q.x + q.w && q.x < o.x + o.w && o.y < q.y + q.h && q.y < o.y + o.h);
  const draw = (el, o) => Object.assign(el.style, { left: o.x / 12 * 100 + '%', top: o.y / 6 * 100 + '%', width: o.w / 12 * 100 + '%', height: o.h / 6 * 100 + '%' });
  p.widgets.forEach((w) => {
    const tile = h('div', 'js-tile', nameOf(w));
    const grip = h('div', 'js-grip');
    tile.append(grip);
    draw(tile, w);
    tile.addEventListener('pointerdown', (e) => {
      e.preventDefault(); e.stopPropagation();
      tile.setPointerCapture(e.pointerId);
      const resize = e.target === grip, r = grid.getBoundingClientRect();
      const cw = r.width / 12, ch = r.height / 6, sx = e.clientX, sy = e.clientY, start = { x: w.x, y: w.y, w: w.w, h: w.h };
      let cur = start;
      tile.classList.add('js-drag');
      const mv = (ev) => {
        const dx = Math.round((ev.clientX - sx) / cw), dy = Math.round((ev.clientY - sy) / ch);
        const o = resize ? { ...start, w: start.w + dx, h: start.h + dy } : { ...start, x: start.x + dx, y: start.y + dy };
        if (fits(w, o)) { cur = o; draw(tile, o); }
      };
      const up = () => {
        tile.removeEventListener('pointermove', mv); tile.removeEventListener('pointerup', up); tile.removeEventListener('pointercancel', up);
        Object.assign(w, cur); render();
      };
      tile.addEventListener('pointermove', mv); tile.addEventListener('pointerup', up); tile.addEventListener('pointercancel', up);
    });
    grid.append(tile);
  });
  return grid;
}

function pagesTab(body) {
  draft.pages.forEach((p, i) => {
    const card = h('div', 'js-card');
    const title = h('input', 'js-input');
    title.value = p.title || '';
    title.addEventListener('change', () => { p.title = title.value.trim() || p.id; });
    card.append(row(h('span', 'js-icon', p.icon || '▫'), title,
      toggle(p.enabled !== false, (on) => { p.enabled = on; }),
      btn('js-mini', '↑', () => moveIn(draft.pages, i, -1)), btn('js-mini', '↓', () => moveIn(draft.pages, i, 1)),
      btn('js-mini js-danger', '✕', () => { if (draft.pages.length > 1) { draft.pages.splice(i, 1); render(); } })));
    const list = h('div', 'js-widgets');
    p.widgets.forEach((w, n) => {
      list.append(row(h('span', 'js-wname', nameOf(w)), h('span', 'js-dim', w.w + '×' + w.h),
        btn('js-mini js-danger', '✕', () => { p.widgets.splice(n, 1); render(); })));
    });
    card.append(gridEditor(p));
    const add = select([['', '+ Add widget…'], ...CATALOG.map((c, k) => [String(k), c[1]])], '', (k) => { if (k !== '') addWidget(p, CATALOG[+k]); });
    card.append(list, row(add));
    body.append(card);
  });
  body.append(btn('js-wide', '+ New page', () => {
    const id = 'page' + Date.now().toString(36);
    draft.pages.push({ id, title: 'New page', icon: '▫', enabled: true, idleSec: null, appearance: null, widgets: [] });
    render();
  }));
}

function gesturesTab(body) {
  for (const [k, n] of GESTURES) {
    const gcfg = draft.jevil.gestures[k] ??= { on: false, action: 'none' };
    const r = row(h('span', 'js-label', n), toggle(gcfg.on !== false, (on) => { gcfg.on = on; }),
      select(GESTURE_ACTIONS, gcfg.action || 'none', (a) => { gcfg.action = a; }));
    if (k === 'knock') r.append(h('span', 'js-dim', 'Sensitivity'), stepper(gcfg.sensitivity ?? 2, 1, 1, 3, String, (v) => { gcfg.sensitivity = v; }));
    body.append(r);
  }
  const edgeTap = draft.jevil.edgeDoubleTap ?? 'mic';
  body.append(row(h('span', 'js-label', 'Double-tap left edge'), select([['none', 'Nothing'], ...Object.entries(TILES).filter(([, a]) => a.kind !== 'switch' && a.kind !== 'danger').map(([k, a]) => [k, a.name])], edgeTap, (a) => { draft.jevil.edgeDoubleTap = a; })));
  body.append(h('div', 'js-note', 'Chop chop also turns on the phone\'s own torch. Pick up fires on any movement.'));
}

function quickTab(body) {
  const q = draft.jevil.quick = norm(draft.jevil.quick);
  q.forEach((k, i) => {
    if (!TILES[k]) return;
    body.append(row(h('span', 'js-icon', iconOf(TILES[k].icon)), h('span', 'js-label', TILES[k].name),
      btn('js-mini', '↑', () => moveIn(q, i, -1)), btn('js-mini', '↓', () => moveIn(q, i, 1)),
      btn('js-mini js-danger', '✕', () => { q.splice(i, 1); render(); })));
  });
  const missing = Object.keys(TILES).filter((k) => !q.includes(k));
  if (missing.length) body.append(row(select([['', '+ Add tile…'], ...missing.map((k) => [k, TILES[k].name])], '', (k) => { if (k) { q.push(k); render(); } })));
}

// Theme presets: the look of every page and of the night clock. Tapping one previews it at once; Save keeps it.
const THEMES = [
  ['halo', 'Halo', '#9CC8FF', ['#000', '#eef1f5', '#9cc8ff', '#c4b5fd'], 'Black, white type, one cool accent. Colour only where something needs you.'],
  ['paper', 'Paper', '#C2391B', ['#f4efe6', '#1d1a16', '#c2391b', '#1f4e8c'], 'Printed paper: warm off-white, ink type, serif headings, hairline rules. Daytime theme.'],
  ['steam', 'Steampunk', '#C9A14A', ['#000000', '#c9a14a', '#b87333', '#4fa38a'], 'Brass and copper on true black: engraved rules, serif small caps, verdigris for OK. OLED-friendly.'],
  ['sketch', 'Sketchbook', '#E8E4DA', ['#000000', '#e8e4da', '#f2d14b', '#6fa8dc'], 'White pencil on a black sketchbook: wobbly hand-drawn frames, handwriting, coloured-pencil highlights. OLED-friendly.'],
  ['phosphor', 'Phosphor', '#39FF6A', ['#000', '#39ff6a', '#b6ff3b', '#ffb000'], 'A green-screen terminal: monospace, square corners, scanlines.'],
  ['jevil', 'Ember', '#FF7A1A', ['#000', '#ff7a1a', '#ff9a4a', '#ffb020'], 'The original black and orange.'],
];
function themeTab(body) {
  draft.display ??= {};
  const cur = draft.display.theme;
  for (const [id, name, accent, sw, note] of THEMES) {
    const swatch = h('div', 'js-sw', ...sw.map((c) => { const s = h('i'); s.style.background = c; return s; }));
    const card = btn('js-theme' + (cur === id ? ' on' : ''), '', () => {
      draft.display.theme = id; draft.display.accent = accent;
      document.documentElement.dataset.theme = document.body.dataset.theme = id; // preview
      document.documentElement.style.setProperty('--accent', accent);
      themeTab(body.replaceChildren() || body);
    });
    card.append(swatch, h('b', null, name), h('span', 'js-dim', note));
    body.append(card);
  }
}

function nightTab(body) {
  const n = draft.jevil.night;
  body.append(
    row(h('span', 'js-label', 'Dim in a dark room'), toggle(n.auto !== false, (on) => { n.auto = on; })),
    row(h('span', 'js-label', 'Night brightness'), stepper(n.brightness ?? 0.05, 0.01, 0.01, 0.3, (v) => Math.round(v * 100) + '%', (v) => { n.brightness = v; })),
    row(h('span', 'js-label', 'Dark at or below (lux)'), stepper(n.darkLux ?? 1, 1, 0, 50, String, (v) => { n.darkLux = v; })),
    row(h('span', 'js-label', 'Light again from (lux)'), stepper(n.lightLux ?? 5, 1, 1, 100, String, (v) => { n.lightLux = v; })),
    h('div', 'js-note', 'Your desk reads 0 lux with the lights off and 6-15 lux with them on.'));
}

// "Connect Claude Code" acts at once on the PC's Claude Code settings (not on Save): hooks + the status line wrapper.
function claudeTab(body) {
  const state = h('span', 'js-dim', 'Checking…');
  const r = row(h('span', 'js-label', 'Connect Claude Code on this PC'), state);
  body.append(r, h('div', 'js-note', 'Shows your Claude Code sessions (name, working / waiting for you / done) and your 5-hour and weekly usage on the deck, and buzzes when a session finishes or needs you. It adds small hooks and wraps the status line in your Claude Code settings; your status line keeps working as before. Turning it off removes them. Takes effect in new Claude Code sessions.'));
  const show = (on) => {
    const t = toggle(on, async (want) => {
      t.disabled = true;
      try {
        const a = await api('/claude/connect?on=' + (want ? 1 : 0), 'POST', 5000);
        toast(a.connected ? 'Claude Code connected' : 'Claude Code disconnected');
        show(a.connected);
      } catch (e) { toast('Could not change the Claude Code settings', 'err'); show(!want); }
    });
    r.replaceChildren(r.firstChild, t);
  };
  api('/claude/connect').then((a) => show(!!a.connected)).catch(() => { state.textContent = 'PC unreachable'; });
}

// Every AI tool the PC knows of: show it or not, where it shows, its name, icon and colour; and how to connect a new one.
const SWATCHES = ['#d97757', '#ff7a1a', '#f59e0b', '#22c55e', '#38bdf8', '#818cf8', '#e879f9', '#e5e7eb'];
function aiTab(body) {
  draft.jevil.ai ??= {};
  draft.jevil.ai.tools ??= {};
  const list = h('div', 'js-ai', h('div', 'js-note', 'Reading the tools on this PC…'));
  const help = h('div', 'js-card');
  body.append(list, help);
  api('/jevil/ai').then((ai) => {
    const tools = ai.tools || [];
    list.replaceChildren(...(tools.length ? tools.map((t) => {
      const p = (draft.jevil.ai.tools[t.id] ??= {});
      const card = h('div', 'js-card');
      const icon = h('input', 'js-input js-icon-in');
      icon.value = p.icon || t.icon || '';
      icon.placeholder = TOOL[t.id]?.[0] || '●';
      icon.maxLength = 2;
      icon.addEventListener('change', () => { p.icon = icon.value.trim() || undefined; });
      const name = h('input', 'js-input');
      name.value = p.name || t.name || t.id;
      name.addEventListener('change', () => { p.name = name.value.trim() || undefined; });
      const sw = h('div', 'js-swatches', ...SWATCHES.map((c) => {
        const b = btn('js-swatch' + ((p.color || t.color) === c ? ' on' : ''), '', () => { p.color = c; sw.querySelectorAll('.js-swatch').forEach((x) => x.classList.toggle('on', x === b)); });
        b.style.background = c;
        return b;
      }));
      card.append(
        row(icon, name, h('span', 'js-dim', t.source), toggle(p.enabled !== false, (on) => { p.enabled = on; })),
        row(sw),
        row(h('span', 'js-label', 'Limits rail'), toggle(p.rail !== false, (on) => { p.rail = on; }),
          h('span', 'js-label', 'Live stage'), toggle(p.stage !== false, (on) => { p.stage = on; }),
          h('span', 'js-label', 'Today chart'), toggle(p.chart !== false, (on) => { p.chart = on; })));
      return card;
    }) : [h('div', 'js-note', 'No AI tools found on this PC yet.')]));
    const exe = '"' + (ai.exe || 'jevil_deck.exe').replace(/\\/g, '/') + '"';
    const code = (s) => h('div', 'js-code', s);
    help.replaceChildren(
      h('div', 'js-label', 'Connect another agent or harness'),
      h('div', 'js-note', 'Add these as its hooks (any tool that can run a command on an event). Replace mytool with its name; it appears here after its first event.'),
      code(exe + ' hook --tool mytool busy --session <id> --project <folder>'),
      code(exe + ' hook --tool mytool step --session <id> --step "Edit main.rs"'),
      code(exe + ' hook --tool mytool waiting --session <id> --message "Allow running tests?"'),
      code(exe + ' hook --tool mytool idle --session <id> --in 1200 --out 340'),
      code(exe + ' hook --tool mytool end --session <id>'),
      h('div', 'js-note', 'Add --stdin when the tool passes its event as JSON on stdin (session id, folder, message and tool name are read from it). Tools without hooks that write their usage limits to a file: add them in bin/ai_providers.json.'));
  }).catch(() => { list.replaceChildren(h('div', 'js-note', 'PC unreachable')); });
}

// sessions change between the agent's state pushes: refresh them every 3 s while a page shows them
setInterval(() => { if (cfg.pages?.some((p) => p.enabled !== false && p.widgets?.some((w) => w.type === 'sessions'))) loadWork(); }, 3000);

// the Android back key closes these first
window.jevilBack = () => {
  // top layer first: the quick panel can open over settings or Watch PC
  if (shade.classList.contains('show')) { closeQuick(); return true; }
  if (ui.classList.contains('show')) { close(); return true; }
  if (viewOpen()) { closeView(); return true; }
  return false;
};

// the console's double tap puts the deck to sleep only on an empty spot, never on a control or an open overlay
window.jevilEmptyAt = (x, y) => {
  if (ui.classList.contains('show') || shade.classList.contains('show')) return false;
  const t = document.elementFromPoint(x, y);
  return !t?.closest('button, input, select, textarea, a, [contenteditable], [role=button], .jx-edge, .jx-ledge, .deck-trackpad, canvas, .volr, .s-list');
};
window.jevilSettings = () => openSettings(); // the console app's "customize" gesture action