// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
// Jevil Deck: watch a PC window or a whole screen on the deck (view only, no control). The hub captures the source
// only while this screen keeps asking for frames (view.rs), so closing it stops the capture within 3 s.
import { API, PANEL_HEADERS, api, h, haptic, toast } from '../main.js';

const ui = h('div', 'jv-view');
ui.hidden = true;
document.body.append(ui);
let src = null, title = '', run = 0;
// What can be watched, for the right-edge scrub: screens first, then windows, as the picker lists them.
let sources = [];
const keep = (list) => { sources = [...list.monitors, ...list.windows].map((s) => ({ id: s.id, title: s.title || s.exe })); return list; };

const closeBtn = () => { const b = h('button', 'jv-x', '✕'); b.addEventListener('click', closeView); return b; };

export async function openView() {
  haptic();
  ui.hidden = false;
  src = null; run++;
  ui.replaceChildren(h('div', 'jv-bar', h('b', null, 'Watch on the deck'), closeBtn()), h('div', 'jv-dim', 'Loading…'));
  let list;
  try { list = keep(await api('/view/sources', 'GET', 5000)); } catch (_) { ui.lastChild.textContent = 'PC unreachable'; return; }
  const pick = (id, name) => { src = id; title = name; watch(); };
  const item = (s, icon) => {
    const b = h('button', 'jv-item');
    b.append(icon, h('span', null, s.title || s.exe));
    b.addEventListener('click', () => pick(s.id, s.title || s.exe));
    return b;
  };
  const appIcon = (exe) => { const i = new Image(); i.className = 'jv-ico'; i.alt = ''; i.src = API + '/procs/icon?name=' + encodeURIComponent(exe); return i; };
  ui.replaceChildren(h('div', 'jv-bar', h('b', null, 'Watch on the deck'), closeBtn()),
    h('div', 'jv-list',
      ...list.monitors.map((m) => item(m, h('span', 'jv-ico', '🖥'))),
      ...list.windows.map((w) => item(w, appIcon(w.exe)))));
}

export function closeView() { ui.hidden = true; src = null; run++; ui.replaceChildren(); }

// states: closed -> picking -> watching <-> waiting (minimised on the PC, or the PC unreachable) -> closed.
// "closed"/"unknown"/"failed" from the hub go back to the picker; Back closes it like the quick panel.
export const viewOpen = () => !ui.hidden;

/** For the right-edge scrub while watching: the sources (re-read in the background) and a switch to one of them. */
export function viewSources() {
  api('/view/sources', 'GET', 5000).then(keep).catch(() => {});
  return { list: sources, at: sources.findIndex((s) => s.id === src) };
}
export function watchSource(s) { if (s.id === src) return; haptic(); src = s.id; title = s.title; watch(); }
const note = h('div', 'jv-note');

async function watch() {
  const me = ++run;
  const canvas = h('canvas', 'jv-canvas');
  const bar = h('div', 'jv-bar jv-over', h('b', null, title), (() => { const b = h('button', 'jv-x', '⇄'); b.addEventListener('click', openView); return b; })(), closeBtn());
  note.textContent = ''; note.hidden = true;
  const say = (t) => { note.textContent = t; note.hidden = !t; };
  ui.replaceChildren(canvas, note, bar);
  // tap the picture to show or hide the bar
  canvas.addEventListener('click', () => bar.classList.toggle('show'));
  bar.classList.add('show');
  setTimeout(() => bar.classList.remove('show'), 2500);
  let seq = 0;
  while (me === run) {
    if (document.hidden) { await new Promise((r) => setTimeout(r, 500)); continue; }
    const started = Date.now();
    try {
      const ctl = new AbortController();
      const t = setTimeout(() => ctl.abort(), 5000);
      const r = await fetch(API + '/view/frame?src=' + encodeURIComponent(src) + '&after=' + seq, { headers: PANEL_HEADERS, cache: 'no-store', signal: ctl.signal });
      clearTimeout(t);
      if (me !== run) break;
      if (r.status === 409) {
        const e = await r.json().catch(() => ({}));
        if (e.code === 'minimised') { say(e.error); await new Promise((r) => setTimeout(r, 1000)); continue; }
        toast(e.error || 'Cannot watch that', 'err'); openView(); return;
      }
      say('');
      if (r.status === 200) {
        seq = +r.headers.get('x-seq') || seq + 1;
        const bmp = await createImageBitmap(await r.blob());
        if (canvas.width !== bmp.width || canvas.height !== bmp.height) { canvas.width = bmp.width; canvas.height = bmp.height; }
        canvas.getContext('2d').drawImage(bmp, 0, 0);
        bmp.close();
      }
    } catch (_) { if (me === run) say('PC unreachable: retrying'); await new Promise((r) => setTimeout(r, 1000)); }
    // at most about 25 frames a second
    const wait = 40 - (Date.now() - started);
    if (wait > 0) await new Promise((r) => setTimeout(r, wait));
  }
}
