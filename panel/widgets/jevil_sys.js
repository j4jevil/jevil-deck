// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
// Jevil Deck: the System page. Four heat rings (CPU, GPU, RAM, VRAM) with a minute of history under each, and a strip of
// what else matters at a glance: GPU temperature, power and fan, the network, disks and uptime. Data: D.state.pc.
import { D, h } from '../main.js';
import { W } from '../registry.js';
import { healthIssues, procSheet } from './jevil_extras.js';
import { pages, goPage } from '../main.js';

// low load in the theme's accent, then its light tint, amber from 70 %, red from 90 %
const css = (v) => getComputedStyle(document.body).getPropertyValue(v).trim();
const heat = (p) => (p >= 90 ? css('--hot') : p >= 70 ? css('--warn') : p >= 40 ? css('--j4') : css('--j1'));
const rate = (b) => (b >= 1e6 ? (b / 1e6).toFixed(1) + ' MB/s' : b >= 1e3 ? Math.round(b / 1e3) + ' KB/s' : Math.round(b) + ' B/s');
const NS = 'http://www.w3.org/2000/svg';
const svg = (tag, attrs) => { const e = document.createElementNS(NS, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); return e; };

function ring(label) {
  const R = 42, C = 2 * Math.PI * R;
  const track = svg('circle', { cx: 50, cy: 50, r: R, class: 'sh-track' });
  const arc = svg('circle', { cx: 50, cy: 50, r: R, class: 'sh-arc', 'stroke-dasharray': C, 'stroke-dashoffset': C });
  const s = svg('svg', { viewBox: '0 0 100 100', class: 'sh-svg' });
  s.append(track, arc);
  const value = h('b', 'sh-v'), sub = h('small', 'sh-sub');
  const spark = svg('polyline', { class: 'sh-spark', fill: 'none' });
  const sp = svg('svg', { viewBox: '0 0 60 20', preserveAspectRatio: 'none', class: 'sh-sparksvg' });
  sp.append(spark);
  const el = h('div', 'sh-ring', h('div', 'sh-dial', s, h('div', 'sh-mid', value, h('span', 'sh-l', label))), sub, sp);
  const hist = [];
  return {
    el,
    set(pct, text, subText) {
      const p = Math.max(0, Math.min(100, pct ?? 0));
      arc.setAttribute('stroke-dashoffset', C * (1 - p / 100));
      arc.style.stroke = heat(p);
      el.style.setProperty('--sh-glow', `color-mix(in srgb, ${heat(p)} ${p >= 70 ? 33 : 13}%, transparent)`);
      value.textContent = text;
      sub.textContent = subText || '';
      hist.push(p); if (hist.length > 60) hist.shift();
      spark.setAttribute('points', hist.map((v, i) => (i * 60) / 59 + ',' + (20 - v / 5)).join(' '));
      spark.style.stroke = heat(p);
    },
  };
}

W['sys-hero'] = {
  needs: ['state'],
  create(box) {
    box.classList.add('w-syshero');
    const cpu = ring('CPU'), gpu = ring('GPU'), ram = ring('RAM'), vram = ring('VRAM');
    const strip = h('div', 'sh-strip');
    box.append(h('div', 'sh-rings', cpu.el, gpu.el, ram.el, vram.el), strip);
    // tap a ring for what is behind it: the processes using CPU or memory, the Game page for the GPU
    const toGame = () => { const i = pages.findIndex((p) => p.id === 'game'); if (i >= 0) goPage(i); };
    cpu.el.addEventListener('click', () => procSheet('cpu'));
    ram.el.addEventListener('click', () => procSheet('mem'));
    gpu.el.addEventListener('click', toGame);
    vram.el.addEventListener('click', toGame);
    const fact = (k, v, hot) => h('span', 'sh-f' + (hot ? ' hot' : ''), h('i', null, k), h('b', null, v));
    return {
      update() {
        const pc = D.state?.pc;
        if (!pc) return;
        const g = pc.gpu || {};
        cpu.set(pc.cpu, Math.round(pc.cpu ?? 0) + '%', pc.cpuTemp != null ? Math.round(pc.cpuTemp) + '°C' : (pc.cpuName || '').replace(/^AMD |^Intel\(R\) Core\(TM\) | \d+-Core Processor$/g, ''));
        gpu.set(g.util, Math.round(g.util ?? 0) + '%', [g.temp != null ? g.temp + '°C' : null, g.power != null ? Math.round(g.power) + ' W' : null].filter(Boolean).join(' · '));
        const rp = pc.ramTotalGb ? (pc.ramUsedGb / pc.ramTotalGb) * 100 : 0;
        ram.set(rp, Math.round(rp) + '%', pc.ramUsedGb?.toFixed(1) + ' / ' + Math.round(pc.ramTotalGb) + ' GB');
        const vp = g.vramTotal ? (g.vramUsed / g.vramTotal) * 100 : 0;
        vram.set(vp, Math.round(vp) + '%', (g.vramUsed ?? 0).toFixed(1) + ' / ' + Math.round(g.vramTotal ?? 0) + ' GB');
        const up = pc.uptimeSec ?? 0;
        const warn = healthIssues().map((x) => h('span', 'sh-warn', '⚠ ' + x));
        const jobs = (D.jevilAlerts?.jobs || []).map((j) => h('span', 'sh-job', '⚙ ' + j.name + ' ' + Math.floor(j.sinceSec / 60) + 'm' + String(j.sinceSec % 60).padStart(2, '0') + 's'));
        strip.replaceChildren(...warn, ...jobs,
          fact('↓', rate(pc.netDownBps ?? 0)), fact('↑', rate(pc.netUpBps ?? 0)),
          g.temp != null ? fact('GPU', g.temp + '°C', g.temp >= 80) : null,
          g.fanRpm != null ? fact('Fan', g.fanRpm ? g.fanRpm + ' rpm' : 'off') : null,
          ...(pc.disks || []).map((d) => fact(d.name, Math.round((d.usedGb / d.totalGb) * 100) + '%', d.usedGb / d.totalGb >= 0.92)),
          fact('Up', up >= 86400 ? Math.floor(up / 86400) + 'd ' + Math.floor((up % 86400) / 3600) + 'h' : Math.floor(up / 3600) + 'h ' + Math.floor((up % 3600) / 60) + 'm'));
      },
    };
  },
};