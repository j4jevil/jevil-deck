// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
// Jevil Deck: the gadget's own microphone (it feeds Sonar's Microphone on the PC). One big mute button, whether the
// stream is live, and its level. State comes from the agent's `phoneMic` block; mute is done on the PC side.
import { D, api, applyState, cfg, h, loadWork, requestPage, requestBack, pages, curPage, goPage, haptic } from '../main.js';
import { W } from '../registry.js';
import { viewOpen, viewSources, watchSource } from './jevil_view.js';

const OUTPUTS = [['auto', 'Auto'], ['headset', 'Headset'], ['tv', 'TV']];

// The comms tile: the gadget mic (mute, live / standby / off, level), where the PC's sound goes (automatic, or forced
// to the headset or the TV), and, during a call, Deafen (F14, bound once in Discord's Keybinds).
W['jevil-mic'] = {
  needs: ['state'],
  create(box, { o }) {
    box.classList.add('w-jmic');
    const title = h('div', 'w-title', o.title || 'Comms');
    const btn = h('button', 'jm-btn');
    const label = h('div', 'jm-state');
    const meter = h('div', 'jm-meter');
    const fill = h('div', 'jm-fill');
    meter.append(fill);
    const deafen = h('button', 'jm-chip', '🎧 Deafen');
    const outs = h('div', 'jm-outs');
    const outBtns = OUTPUTS.map(([k, name]) => {
      const b = h('button', 'jm-chip', name);
      b.addEventListener('click', () => api('/jevil/output?to=' + k, 'POST').catch(() => {}));
      outs.append(b);
      return [k, b];
    });
    // boost: each tap steps 0 → +6 → +12 → +18 dB → 0 (PC side, soft-limited)
    const boost = h('button', 'jm-chip', 'Boost');
    boost.addEventListener('click', () => {
      const g = D.state?.phoneMic?.gainDb ?? 0;
      const next = [0, 6, 12, 18][([0, 6, 12, 18].indexOf(g) + 1) % 4];
      api('/phone-mic/gain?db=' + next, 'POST').then((r) => { if (r?.mic && D.state) applyState({ ...D.state, phoneMic: r.mic }); }).catch(() => {});
    });
    const row = h('div', 'jm-row', boost, deafen, outs);
    box.append(title, btn, label, meter, row);
    deafen.addEventListener('click', () => api('/jevil/key?k=f14', 'POST').catch(() => {}));
    let busy = false;
    btn.addEventListener('click', async () => {
      const m = D.state?.phoneMic;
      if (busy || !m) return;
      busy = true;
      try {
        const r = await api('/phone-mic/mute?muted=' + !m.muted, 'POST');
        if (r?.mic && D.state) applyState({ ...D.state, phoneMic: r.mic });
      } catch (_) {} finally { busy = false; }
    });
    return {
      update() {
        const m = D.state?.phoneMic;
        const ctx = D.state?.jevil?.context || {};
        const live = m?.state === 'live';
        const muted = !!m?.muted;
        box.classList.toggle('live', live && !muted);
        box.classList.toggle('muted', muted);
        btn.textContent = muted ? '🔇' : '🎙️';
        btn.setAttribute('aria-label', muted ? 'Unmute desk mic' : 'Mute desk mic');
        label.textContent = !m ? 'No PC' : muted ? 'Muted' : live ? 'Live' : m.wanted ? 'Starting' : 'Standby';
        title.textContent = ctx.call && ctx.callApps?.length ? 'In call · ' + ctx.callApps[0].replace(/\.exe$/i, '') : (o.title || 'Comms');
        const pct = live && !muted ? Math.max(0, Math.min(100, ((m.level ?? -90) + 60) / 60 * 100)) : 0;
        fill.style.width = pct + '%';
        deafen.hidden = !ctx.call;
        const g = m?.gainDb ?? 0;
        boost.textContent = g ? 'Boost +' + g + ' dB' : 'Boost off';
        boost.classList.toggle('on', g > 0);
        const cur = ctx.outputForced || 'auto';
        for (const [k, b] of outBtns) {
          b.classList.toggle('on', k === cur);
          if (k === 'headset') b.textContent = ctx.headset ? ctx.headset.split(' ')[0] : 'Headset';
          b.disabled = k === 'headset' && !ctx.headset;
        }
      },
    };
  },
};

// Context switching: the PC says what is going on (jevil.context.mode); the panel's own switcher shows the page for
// it (countdown, no switch while touched, back to where it was when the context ends). Pause rules 1 h stops it.
// The console's twist gesture (and others mapped to nextPage/prevPage) turn pages through this.
window.jevilPage = (d) => {
  let i = curPage;
  do i += d; while (pages[i]?.auto);
  if (i >= 0 && i < pages.length) goPage(i);
};

const CONTEXT_PAGES = { game: ['game', 7, 'Game'], call: ['audio', 8, 'Call'], media: ['media', 3, 'Media'] };
let lastMode = null;
setInterval(() => {
  const s = D.state;
  const mode = s?.jevil?.context?.mode;
  if (!mode || mode === lastMode) return;
  const prev = lastMode;
  lastMode = mode;
  if (prev === null) return; // the first reading after loading is where things already are
  if (CONTEXT_PAGES[prev]) requestBack('jevil-' + prev);
  if (s.rulesPaused && s.rulesPaused > Date.now()) return;
  const target = CONTEXT_PAGES[mode];
  if (target) requestPage({ page: target[0], rule: 'jevil-' + mode, name: target[2], hold: true, priority: target[1] });
}, 1000);

// A Claude session that needs an answer brings the AI page up (and goes back when it's answered); ten idle minutes at
// the PC take the deck home.
let aiNeeds = false, idleHome = false, beat = 0;
setInterval(() => {
  if (++beat % 4 === 0) loadWork(); // the AI widgets may not be on screen to keep it fresh
  const s = D.state;
  if (s?.rulesPaused && s.rulesPaused > Date.now()) return;
  const needs = (D.work?.sessions || []).some((x) => x.permission || x.status === 'waiting');
  if (needs !== aiNeeds) {
    aiNeeds = needs;
    if (needs) requestPage({ page: 'ai', rule: 'jevil-ai', name: 'Claude needs you', hold: true, priority: 9 });
    else requestBack('jevil-ai');
  }
  const idle = (s?.jevil?.idleSec ?? 0) >= 600;
  if (idle !== idleHome) {
    idleHome = idle;
    const home = window.jevilHome || cfg.homePage || 'system';
    if (idle && !aiNeeds) requestPage({ page: home, rule: 'jevil-idle', name: 'Home', priority: 1 });
  }
}, 1000);

// Chat notifications from the PC: a banner across the top for a few seconds.
let noteSince = null, noteBusy = false;
const noteIcon = { Discord: '🎮', WhatsApp: '💬', Telegram: '✈️', Signal: '🔵', Slack: '#', Teams: '👥', Messenger: '💭', Instagram: '📷' };
function showNote(n) {
  document.querySelector('.jn-banner')?.remove();
  const b = h('div', 'jn-banner', h('span', 'jn-ic', noteIcon[n.app] || '🔔'),
    h('div', 'jn-txt', h('div', 'jn-top', h('b', null, n.title || n.app), h('span', null, n.app)), n.body ? h('div', 'jn-body', n.body) : null));
  b.addEventListener('click', () => b.remove());
  document.body.append(b);
  haptic();
  setTimeout(() => { b.classList.add('out'); setTimeout(() => b.remove(), 400); }, 7000);
}
setInterval(async () => {
  if (noteBusy) return; // a slow answer must not be asked for twice with the same `since`
  noteBusy = true;
  try {
    const list = await api('/jevil/notes?since=' + (noteSince ?? 0));
    if (!Array.isArray(list)) return;
    const newest = list.reduce((m, n) => Math.max(m, n.id), noteSince ?? 0);
    if (noteSince !== null) list.forEach((n, i) => setTimeout(() => showNote(n), i * 1500));
    noteSince = newest;
  } catch (_) {} finally { noteBusy = false; }
}, 4000);

// Jevil theme: pure black for OLED. Widgets paint their surfaces with neutral greys (rgba(255,255,255,.04..),
// #10141a ...) hard-coded in style.css; those become black with a thin outline. Coloured fills (meters, charts,
// accent buttons) are left alone: only grey (r = g = b within a few units) and dim surfaces are touched.
function greySurface(bg) {
  const m = bg.match(/rgba?\(([\d.]+), ([\d.]+), ([\d.]+)(?:, ([\d.]+))?\)/);
  if (!m) return false;
  const [r, g, b] = [+m[1], +m[2], +m[3]], a = m[4] === undefined ? 1 : +m[4];
  if (a === 0 || (r === 0 && g === 0 && b === 0)) return false;
  const neutral = Math.max(r, g, b) - Math.min(r, g, b) <= 12;
  return neutral && (a <= 0.2 ? r > 200 : Math.max(r, g, b) < 50);
}
// Paper turns the same grey surfaces into paper, and near-white hard-coded text into ink.
function lightText(c) {
  const m = c.match(/rgba?\(([\d.]+), ([\d.]+), ([\d.]+)/);
  if (!m) return '';
  const lo = Math.min(+m[1], +m[2], +m[3]), spread = Math.max(+m[1], +m[2], +m[3]) - lo;
  return spread > 40 ? '' : lo > 190 ? 'var(--text)' : lo > 90 ? 'var(--muted)' : '';
}
// On paper, opaque near-black surfaces (buttons and rows other themes paint #000) are paper too.
const darkSurface = bg => { const m = bg.match(/rgba?\(([\d.]+), ([\d.]+), ([\d.]+)(?:, ([\d.]+))?\)/); return !!m && (m[4] === undefined || +m[4] >= 0.6) && Math.max(+m[1], +m[2], +m[3]) < 70; };
function blackout(root, paper) {
  for (const e of [root, ...root.querySelectorAll('*')]) {
    if (!(e instanceof HTMLElement) || e.dataset.jb) continue;
    const s = getComputedStyle(e);
    const ink = paper && !e.closest('.p-btn') && lightText(s.color);
    if (ink) e.style.color = ink;
    if (!greySurface(s.backgroundColor) && !(paper && darkSurface(s.backgroundColor) && !e.style.background && !e.style.backgroundColor)) continue;
    e.dataset.jb = '1';
    e.style.backgroundColor = paper ? 'var(--card)' : '#000';
    if (parseFloat(s.borderTopWidth) === 0) e.style.boxShadow = 'inset 0 0 0 1px var(--line)';
  }
}
let pending = null;
const sweep = () => { pending = null; const th = document.body.dataset.theme; if (['jevil', 'halo', 'phosphor', 'paper', 'steam', 'sketch'].includes(th)) blackout(document.body, th === 'paper'); };
// Paper recolours new nodes at once (observer callbacks run before paint), so re-rendered text never flashes white.
new MutationObserver((recs) => {
  if (document.body.dataset.theme === 'paper') { for (const r of recs) for (const n of r.addedNodes) if (n instanceof HTMLElement) blackout(n, true); else if (n.parentElement) blackout(n.parentElement, true); return; }
  pending ??= setTimeout(sweep, 250);
}).observe(document.documentElement, { childList: true, subtree: true });
setTimeout(sweep, 500);

// Edge scrub: slide a finger along the right edge to pick a page; the edge's height is split between the pages, a
// ladder of their names shows which one the finger is on, and lifting the finger goes there. A tap that does not
// slide is passed through to whatever is under it. The right edge, because the top one pulls down Android's shade.
const strip = h('div', 'jx-edge');
const ladder = h('div', 'jx-ladder');
document.body.append(strip, ladder);
// While Watch PC is open the same scrub picks the PC window or screen to watch instead of a page.
let scrub = null;
const pick = (y, n) => Math.max(0, Math.min(n - 1, Math.floor(y / window.innerHeight * n)));
// A wheel: the picked name sits in the middle and the others roll away above and below it, tilting and fading.
const ROW = 48, TILT = 24, SHOWN = 3.5;
function showLadder(i, names, windows) {
  ladder.classList.toggle('win', windows);
  if (ladder.childElementCount !== names.length || ladder.dataset.names !== names.join('\n')) {
    ladder.replaceChildren(...names.map((name) => h('div', null, name)));
    ladder.dataset.names = names.join('\n');
  }
  [...ladder.children].forEach((el, n) => {
    const d = n - i, far = Math.abs(d);
    el.classList.toggle('on', d === 0);
    el.style.transform = `translateY(calc(-50% + ${d * ROW}px)) rotateX(${-d * TILT}deg) scale(${d === 0 ? 1.12 : 1 - far * 0.06})`;
    el.style.opacity = far > SHOWN ? 0 : 1 - far / (SHOWN + 1);
  });
  ladder.classList.add('show');
}
strip.addEventListener('pointerdown', (e) => {
  const watching = viewOpen() ? viewSources() : null;
  const names = watching ? watching.list.map((s) => s.title) : pages.map((p, n) => p.title || String(n + 1));
  if (names.length < 2) return;
  strip.setPointerCapture(e.pointerId);
  scrub = { y0: e.clientY, x0: e.clientX, i: -1, moved: false, names, watching };
});
strip.addEventListener('pointermove', (e) => {
  if (!scrub) return;
  if (!scrub.moved && Math.abs(e.clientY - scrub.y0) < 10) return;
  scrub.moved = true;
  const i = pick(e.clientY, scrub.names.length);
  if (i !== scrub.i) { scrub.i = i; haptic(); showLadder(i, scrub.names, !!scrub.watching); }
});
const end = (e) => {
  if (!scrub) return;
  const s = scrub;
  scrub = null;
  ladder.classList.remove('show');
  if (s.moved) {
    if (s.watching) watchSource(s.watching.list[s.i]);
    else if (s.i !== curPage) goPage(s.i, Math.abs(s.i - curPage) > 1);
    return;
  }
  if (e.type !== 'pointerup') return;
  strip.style.pointerEvents = 'none';
  const under = document.elementFromPoint(s.x0, s.y0);
  strip.style.pointerEvents = '';
  under?.click();
};
strip.addEventListener('pointerup', end);
strip.addEventListener('pointercancel', end);

// On the GPU: which apps hold graphics memory (local AI models: ComfyUI, llama.cpp, Ollama ...), from the PC's
// /jevil/gpu, with the card's total from the state.
W['jevil-ai'] = {
  needs: ['state'],
  create(box, { o }) {
    box.classList.add('w-jai');
    const list = h('div', 'jai-list', h('div', 'empty', 'Reading…'));
    const today = h('div', 'jai-today'), local = h('div', 'jai-local');
    box.append(h('div', 'w-title', o.title || 'AI on this PC'), today, local, list);
    let alive = true;
    const big = (n) => n >= 1e6 ? (n / 1e6).toFixed(1) + 'M' : n >= 1e3 ? Math.round(n / 1e3) + 'k' : String(n);
    const showAi = (ai) => {
      // tokens today per tool: fresh input + output, with the cache reads apart (they are far larger and far cheaper)
      today.replaceChildren(...(ai.today || []).map((t) => h('div', 'jai-chip', h('b', null, big(t.input + t.output)), ' ' + t.name + ' today',
        h('small', null, ' · ' + big(t.cacheRead) + ' cached'))));
      const rows = [];
      for (const m of ai.local?.ollama?.models || []) {
        const left = m.expiresAt ? Math.round((Date.parse(m.expiresAt) - Date.now()) / 60000) : null;
        rows.push(h('div', 'jai-chip', '🦙 ', h('b', null, m.name), ' · ' + (m.vramMb >= 1024 ? (m.vramMb / 1024).toFixed(1) + ' GB' : m.vramMb + ' MB') + (left > 0 ? ' · unloads in ' + left + ' min' : '')));
      }
      if (ai.local?.ollama && !rows.length) rows.push(h('div', 'jai-chip', '🦙 Ollama · no model loaded'));
      const c = ai.local?.comfy;
      if (c) rows.push(h('div', 'jai-chip' + (c.running ? ' on' : ''), '🎨 ComfyUI · ' + (c.running ? 'rendering' : 'idle') + (c.pending ? ' · ' + c.pending + ' queued' : '')));
      local.replaceChildren(...rows);
    };
    const load = async () => {
      if (!alive) return;
      try { showAi(await api('/jevil/ai')); } catch (_) {}
      try {
        const apps = await api('/jevil/gpu');
        const total = (D.state?.pc?.gpu?.vramTotal ?? 0) * 1024 || Math.max(1, ...apps.map((a) => a.mb)); // vramTotal is in GB
        list.replaceChildren(...(apps.length ? apps.map((a) => {
          const bar = h('div', 'jai-bar');
          bar.style.width = Math.min(100, (a.mb / total) * 100) + '%';
          return h('div', 'jai-row', h('div', 'jai-top', h('span', 'jai-name', a.name), h('span', 'jai-mb', a.mb >= 1024 ? (a.mb / 1024).toFixed(1) + ' GB' : a.mb + ' MB')), h('div', 'jai-track', bar));
        }) : [h('div', 'empty', 'No app is holding GPU memory')]));
      } catch (_) {}
      setTimeout(load, 5000);
    };
    load();
    return { update() {}, destroy() { alive = false; } };
  },
};