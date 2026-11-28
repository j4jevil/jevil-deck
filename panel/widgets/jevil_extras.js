// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
// Jevil Deck extras that cost the phone nothing extra: alerts when a long Claude turn or build finishes, the morning
// brief, lift-to-peek, health warnings, and the PC's window switcher. Alerts and jobs ride the same 4 s beat as the
// work list; the window list is fetched only while it is on screen.
import { D, api, h, haptic, pages, goPage, curPage, wxIcon, t, LOCALE } from '../main.js';
import { W } from '../registry.js';

// ---------------------------------------------------------------- finished turns and jobs
let seenAlert = null;
const dur = (s) => (s >= 3600 ? Math.floor(s / 3600) + 'h ' + Math.floor((s % 3600) / 60) + 'm' : s >= 60 ? Math.floor(s / 60) + 'm ' + (s % 60) + 's' : s + 's');

function banner(icon, title, sub, body, onTap) {
  document.querySelector('.jn-banner')?.remove();
  const b = h('div', 'jn-banner jx-done', h('span', 'jn-ic', icon),
    h('div', 'jn-txt', h('div', 'jn-top', h('b', null, title), h('span', null, sub)), body ? h('div', 'jn-body', body) : null));
  b.addEventListener('click', () => { b.remove(); onTap?.(); });
  document.body.append(b);
  haptic();
  setTimeout(() => { b.classList.add('out'); setTimeout(() => b.remove(), 400); }, 15000);
}

async function pollAlerts() {
  try {
    const a = await api('/jevil/alerts');
    D.jevilAlerts = a;
    const fresh = (a.done || []).filter((d) => seenAlert !== null && d.at > seenAlert);
    seenAlert = Math.max(seenAlert ?? 0, ...(a.done || []).map((d) => d.at), Date.now() - 5000);
    for (const d of fresh) {
      if (d.kind === 'claude') banner('✳', d.name + ' finished', dur(d.tookSec), d.summary, () => goPage(pages.findIndex((p) => p.id === 'ai')));
      else banner('⚙', d.name + ' done', dur(d.tookSec));
    }
  } catch (_) {}
}
setInterval(pollAlerts, 4000);

// ---------------------------------------------------------------- lift to peek (console pickUp gesture -> "peek")
// Whatever matters most right now: a question from Claude, else what's playing, else home.
window.jevilPeek = () => {
  const ai = (D.work?.sessions || []).some((x) => x.permission || x.status === 'waiting');
  const playing = D.state?.media?.playing || D.state?.media?.status === 'playing';
  const id = ai ? 'ai' : playing ? 'audio' : 'system';
  const i = pages.findIndex((p) => p.id === id);
  if (i >= 0 && i !== curPage) goPage(i);
};

// ---------------------------------------------------------------- morning brief: first look of the day, 5:00-12:00
const BRIEF_KEY = 'jevilBrief';
function brief() {
  const now = new Date();
  const day = localDay(now);
  if (now.getHours() < 5 || now.getHours() >= 12 || localStorage.getItem(BRIEF_KEY) === day) return;
  if (!D.state?.pc || !D.weather?.current) return; // wait until the data is in
  localStorage.setItem(BRIEF_KEY, day);
  const w = D.weather, c = w.current, dl = w.daily || {};
  const hi = dl.temperature_2m_max?.[0], lo = dl.temperature_2m_min?.[0];
  const rows = [];
  rows.push(h('div', 'mb-row', h('span', 'mb-big', wxIcon(c.weather_code, c.is_day) + ' ' + Math.round(c.temperature_2m) + '°'),
    h('span', 'mb-sub', [hi != null ? '↑' + Math.round(hi) + '° ↓' + Math.round(lo) + '°' : '', (cfgCity() || '')].filter(Boolean).join(' · '))));
  for (const p of D.quotas?.providers || []) {
    const ls = (p.limits || []).map((l) => l.label + ' ' + l.percent + '%').join(' · ');
    if (ls) rows.push(h('div', 'mb-row', h('b', null, p.name), h('span', 'mb-sub', ls)));
  }
  const box = h('div', 'mb-card', h('div', 'mb-hello', greeting(now)), h('div', 'mb-date', now.toLocaleDateString(LOCALE, { weekday: 'long', day: 'numeric', month: 'long' })), ...rows);
  api('/jevil/history?range=month').then((hs) => {
    const y = localDay(new Date(now - 864e5));
    const b = (hs.buckets || []).find((x) => x.key === y);
    if (!b) return;
    const cost = Object.values(b.tools || {}).reduce((s, x) => s + (x.cost || 0), 0);
    if (cost > 0) box.append(h('div', 'mb-row', h('b', null, 'Yesterday'), h('span', 'mb-sub', '$' + cost.toFixed(2) + ' of AI')));
  }).catch(() => {});
  const ov = h('div', 'mb-ov', box);
  const close = () => { ov.classList.add('out'); setTimeout(() => ov.remove(), 400); };
  ov.addEventListener('click', close);
  document.body.append(ov);
  setTimeout(close, 45000);
}
const localDay = (d) => d.getFullYear() + '-' + String(d.getMonth() + 1).padStart(2, '0') + '-' + String(d.getDate()).padStart(2, '0');
const greeting = (d) => (d.getHours() < 12 ? 'Good morning' : 'Hello');
const cfgCity = () => document.querySelector('.wx-city')?.textContent || '';
setInterval(brief, 20000);
window.jevilBrief = () => { localStorage.removeItem(BRIEF_KEY); brief(); }; // for testing

// ---------------------------------------------------------------- health: what deserves a look on the System page
export function healthIssues() {
  const pc = D.state?.pc;
  if (!pc) return [];
  const out = [];
  for (const d of pc.disks || []) if (d.usedGb / d.totalGb >= 0.92) out.push(d.name + ' ' + Math.round((d.usedGb / d.totalGb) * 100) + '% full');
  const g = pc.gpu || {};
  if (g.temp != null && g.temp >= (g.tempMax || 85) - 5) out.push('GPU ' + g.temp + '°C');
  if (pc.cpuTemp != null && pc.cpuTemp >= 85) out.push('CPU ' + Math.round(pc.cpuTemp) + '°C');
  if (pc.ramTotalGb && pc.ramUsedGb / pc.ramTotalGb >= 0.9) out.push('RAM ' + Math.round((pc.ramUsedGb / pc.ramTotalGb) * 100) + '%');
  if (g.vramTotal && g.vramUsed / g.vramTotal >= 0.95) out.push('VRAM full');
  return out;
}

// ---------------------------------------------------------------- window switcher
W['pc-windows'] = {
  needs: [],
  create(box) {
    box.classList.add('w-pcwin');
    const list = h('div', 'pw-list');
    box.append(h('div', 'w-title', 'Windows'), list);
    let timer = null, seen = false;
    new IntersectionObserver((e) => { seen = e[0].isIntersecting; if (seen) load(); }).observe(box);
    const load = async () => {
      if (!seen) return; // only while on screen
      try {
        const { windows } = await api('/jevil/windows');
        list.replaceChildren(...windows.map((w) => {
          const ico = h('img', 'pw-ico');
          ico.src = '/api/procs/icon?name=' + encodeURIComponent(w.exe);
          ico.onerror = () => ico.remove();
          const row = h('button', 'pw-row' + (w.front ? ' front' : ''), ico, h('span', 'pw-t', w.title));
          row.addEventListener('click', async () => { haptic(); await api('/jevil/focus?hwnd=' + w.hwnd).catch(() => {}); load(); });
          return row;
        }));
      } catch (_) {}
    };
    return {
      update() { if (!timer) timer = setInterval(load, 5000); },
    };
  },
};
// ---------------------------------------------------------------- the deck's sheet: one overlay for detail views
export function sheet(title, body) {
  document.querySelector('.jx-sheet')?.remove();
  const close = h('button', 'jx-x', '✕');
  const s = h('div', 'jx-sheet', h('div', 'jx-card', h('div', 'jx-top', h('b', null, title), close), body));
  const shut = () => { s.classList.add('out'); setTimeout(() => s.remove(), 250); };
  close.addEventListener('click', shut);
  s.addEventListener('click', (e) => { if (e.target === s) shut(); });
  document.body.append(s);
  return { el: s, shut };
}

/** Top processes by CPU or memory, in a sheet; tap one to bring its window up. */
export async function procSheet(by) {
  const list = h('div', 'jx-procs');
  sheet(by === 'mem' ? 'Top memory' : 'Top CPU', list);
  const load = async () => {
    try {
      const d = await api('/procs?top=40');
      const g = [...(d.groups || [])].sort((a, b) => (by === 'mem' ? b.memMb - a.memMb : b.cpu - a.cpu)).slice(0, 10);
      const max = Math.max(1, ...g.map((x) => (by === 'mem' ? x.memMb : x.cpu)));
      list.replaceChildren(...g.map((x) => {
        const v = by === 'mem' ? x.memMb : x.cpu;
        const bar = h('i'); bar.style.width = (v / max) * 100 + '%';
        return h('div', 'jx-p', h('span', 'jx-pn', x.title || x.name), h('span', 'jx-pb', bar), h('b', null, by === 'mem' ? (v >= 1024 ? (v / 1024).toFixed(1) + ' GB' : Math.round(v) + ' MB') : v.toFixed(1) + '%'));
      }));
    } catch (_) {}
  };
  await load();
  const t = setInterval(() => (list.isConnected ? load() : clearInterval(t)), 2000);
}

/** Brings the PC window whose title contains `text` to the front (a Claude session's terminal, say). */
export async function focusTitled(text) {
  if (!text) return false;
  const { windows } = await api('/jevil/windows');
  const w = windows.find((x) => x.title.includes(text));
  if (!w) return false;
  haptic();
  await api('/jevil/focus?hwnd=' + w.hwnd);
  return true;
}

// ---------------------------------------------------------------- home follows the work: AI while a Claude session runs
setInterval(() => {
  const busy = (D.work?.sessions || []).some((s) => s.status === 'busy' || s.status === 'waiting' || s.permission);
  window.jevilHome = busy ? 'ai' : 'system';
}, 2000);


// What the deck shows, for scripts and agents on the PC (GET /api/deck): sent when the page or theme changes, and
// every 30 s so the hub can tell the deck is there.
let deckSent = '', deckAt = 0;
setInterval(() => {
  const p = pages[curPage];
  const q = new URLSearchParams({ page: p?.id || '', pageTitle: p?.title || '', theme: document.body.dataset.theme || '' }).toString();
  if (q === deckSent && Date.now() - deckAt < 30_000) return;
  deckSent = q; deckAt = Date.now();
  api('/deck/report?' + q, 'POST').catch(() => {});
}, 1000);
