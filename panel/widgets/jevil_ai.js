// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
// Jevil Deck: the AI command center. A rail of every usage limit, the live session on a stage, today's tokens by hour,
// and the AI programs on this PC. Data: /api/quotas and /api/work (main.js polls them), /api/jevil/ai and /api/jevil/gpu.
import { D, cfg, api, buzz, h, fmtHM, fmtDur, shortDur, toast } from '../main.js';
import { sheet, focusTitled } from './jevil_extras.js';
import { W } from '../registry.js';

export const TOOL = { claude: ['✳', 'Claude', '#d97757'], codex: ['◎', 'Codex', '#e5e7eb'], antigravity: ['✦', 'Antigravity', '#38bdf8'] };
// a tool's look: the user's choice (Customize › AI tools), else what ai_providers.json says, else the built-in default
export const toolPrefs = (id) => cfg.jevil?.ai?.tools?.[String(id).split('@')[0]] || {};
// Halo keeps colour for meaning, so Claude (the deck's main tool) takes the theme accent instead of its brand coral
const tool = (id) => {
  const t = toolLook(id);
  if (['halo', 'phosphor', 'paper', 'steam', 'sketch'].includes(document.body.dataset.theme) && String(id).split('@')[0] === 'claude' && !toolPrefs('claude').color) t[2] = getComputedStyle(document.body).getPropertyValue('--j1').trim();
  return t;
};
const toolLook = (id) => {
  const base = String(id).split('@')[0];
  const def = TOOL[base] || ['●', base, '#94a3b8'];
  const file = (aiData?.tools || []).find((t) => t.id === base) || {};
  const p = toolPrefs(base);
  return [p.icon || file.icon || def[0], p.name || (TOOL[base] ? def[1] : file.name || def[1]), p.color || file.color || def[2]];
};
const shows = (id, where) => { const p = toolPrefs(id); return p.enabled !== false && p[where] !== false; };
const big = (n) => n >= 1e9 ? (n / 1e9).toFixed(1) + 'B' : n >= 1e6 ? (n / 1e6).toFixed(1) + 'M' : n >= 1e3 ? Math.round(n / 1e3) + 'k' : String(n || 0);
const STALE_MS = 24 * 3600_000;
const heatColor = (p) => p >= 95 ? '#ef4444' : p >= 80 ? '#f59e0b' : null;

// One shared poll of /jevil/ai for the widgets that use it, every 5 s while any is on screen.
let aiData = null, aiUsers = 0, aiTimer = 0, aiFetching = false;
const aiSubs = new Set();
const aiPoll = async () => {
  aiFetching = true;
  try { aiData = await api('/jevil/ai'); aiSubs.forEach((f) => f()); } catch (_) {}
  aiFetching = false;
  aiTimer = aiUsers ? setTimeout(aiPoll, 5000) : 0;
};
const useAi = (f) => { aiSubs.add(f); aiUsers++; if (!aiTimer && !aiFetching) aiPoll(); else if (aiData) f(); return () => { aiSubs.delete(f); aiUsers--; }; };

// ---------------------------------------------------------------- limits rail
W['ai-rail'] = {
  needs: ['quotas', 'tick'],
  create(box) {
    box.classList.add('w-airail');
    const row = h('div', 'air-row', h('div', 'empty', 'Waiting for usage data…'));
    box.append(row);
    let lastDraw = 0;
    const draw = () => {
      lastDraw = Date.now();
      const ps = (D.quotas?.providers || []).filter((p) => shows(p.id, 'rail'));
      if (!ps.length) return;
      const now = Date.now();
      let heat = 0;
      const items = [];
      for (const p of ps) {
        const [icon, name, color] = tool(p.id);
        const stale = p.updatedAt && now - p.updatedAt > STALE_MS;
        if (!p.limits?.length) {
          items.push(h('div', 'air-item air-chip' + (stale ? ' stale' : ''), h('span', 'air-ic', icon), h('span', 'air-name', name), h('span', 'air-sub', p.extra || 'no limit data')));
          continue;
        }
        for (const l of p.limits) {
          const pct = Math.max(0, Math.min(100, l.percent));
          if (!stale) heat = Math.max(heat, pct);
          const win = (l.windowSec || 0) * 1000, left = l.resetsAt ? l.resetsAt - now : 0;
          const elapsed = win && l.resetsAt ? Math.min(1, Math.max(0, 1 - left / win)) : null;
          const fill = h('i', 'air-fill');
          fill.style.width = pct + '%';
          const c = (!stale && heatColor(pct)) || color;
          fill.style.background = c;
          const track = h('div', 'air-track', fill);
          if (l.forecastAt && left > 0) {
            // where it would end by the reset at the last hour's pace
            const proj = Math.min(100, pct + ((100 - pct) / Math.max(1, l.forecastAt - now)) * left);
            const ghost = h('i', 'air-ghost');
            ghost.style.left = pct + '%';
            ghost.style.width = (proj - pct) + '%';
            ghost.style.background = c;
            track.append(ghost);
          }
          if (elapsed != null) { const tick = h('i', 'air-pace'); tick.style.left = elapsed * 100 + '%'; track.append(tick); }
          const note = stale ? 'as of ' + new Date(p.updatedAt).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
            : l.forecastAt ? 'full at ' + fmtHM(new Date(l.forecastAt))
            : left > 0 ? 'resets in ' + fmtDur(left) : '';
          items.push(h('div', 'air-item' + (stale ? ' stale' : '') + (l.forecastAt ? ' warn' : ''),
            h('div', 'air-top', h('span', 'air-ic', icon), h('span', 'air-name', name + ' ' + String(l.label).replace('5 hours', '5h').toLowerCase()), h('b', 'air-pct', Math.round(pct) + '%')),
            track, h('div', 'air-note', note)));
        }
      }
      row.replaceChildren(...items);
      // the AI page warms as the nearest live limit fills up
      document.documentElement.style.setProperty('--ai-heat', String(Math.max(0, (heat - 50) / 50)));
    };
    return { update(kind) { if (kind !== 'tick' || Date.now() - lastDraw > 30_000) draw(); } };
  },
};

// ---------------------------------------------------------------- live session stage
const S_RANK = { waiting: 0, busy: 1, shell: 2, idle: 3 };
W['ai-live'] = {
  needs: ['work', 'tick'],
  create(box) {
    box.classList.add('w-ailive');
    const stage = h('div', 'ail-stage', h('div', 'empty', 'No AI sessions yet'));
    const chips = h('div', 'ail-chips');
    box.append(stage, chips);
    let shownWaiting = null, shown = null, lastStep = '', timerEl = null, cur = null, pick = null, list = [];
    // swipe up/down on the stage (left/right turns pages) or tap a chip to switch sessions; the alarm still jumps to a waiting one
    const pickAt = (i) => { if (!list.length) return; pick = list[(i + list.length) % list.length].id; draw(); };
    let y0 = null;
    stage.addEventListener('pointerdown', (e) => { y0 = e.clientY; });
    stage.addEventListener('pointerup', (e) => { if (y0 == null) return; const dy = e.clientY - y0; y0 = null; if (Math.abs(dy) > 30) pickAt(list.findIndex((s) => s.id === cur?.id) + (dy < 0 ? 1 : -1)); });
    stage.addEventListener('wheel', (e) => pickAt(list.findIndex((s) => s.id === cur?.id) + (e.deltaY > 0 ? 1 : -1)), { passive: true });
    stage.style.touchAction = 'pan-x';
    const mmss = (ms) => { const s = Math.floor(ms / 1000); return s >= 3600 ? Math.floor(s / 3600) + 'h ' + String(Math.floor(s / 60) % 60).padStart(2, '0') + 'm' : Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0'); };
    const draw = () => {
      const all = (D.work?.sessions || []).filter((s) => shows(s.tool, 'stage')).sort((a, b) => (S_RANK[a.status] ?? 9) - (S_RANK[b.status] ?? 9) || b.since - a.since);
      list = all;
      const waiting = all.find((s) => s.permission) || all.find((s) => s.status === 'waiting');
      if (waiting && waiting.id !== cur?.id && waiting.id !== shownWaiting) { pick = waiting.id; shownWaiting = waiting.id; }
      cur = all.find((s) => s.id === pick) || all[0];
      if (!cur) { stage.replaceChildren(h('div', 'empty', 'No AI sessions in the last 12 hours')); chips.replaceChildren(); box.className = box.className.replace(/ ail-(busy|waiting|idle)/g, ''); return; }
      const s = cur;
      const [icon, toolName, color] = tool(s.tool);
      box.className = box.className.replace(/ ail-(busy|waiting|idle)/g, '') + ' ail-' + (s.status === 'shell' ? 'busy' : s.status);
      box.style.setProperty('--ail-c', color);
      const step = s.status === 'waiting' ? '⚠ ' + (s.waitingFor || 'Needs your answer')
        : s.status === 'busy' || s.status === 'shell' ? '▸ ' + (s.lastTool || 'Thinking…')
        : Date.now() - s.since < 60_000 ? 'Idle · just finished' : 'Idle · last active ' + shortDur(Date.now() - s.since) + ' ago';
      const stepEl = h('div', 'ail-step', step);
      if (shown === s.id && step !== lastStep) stepEl.classList.add('in'); // a new step slides in
      shown = s.id; lastStep = step;
      timerEl = h('span', 'ail-timer', s.status === 'idle' ? '' : mmss(Date.now() - s.since));
      const kids = [
        tapToFocus(h('div', 'ail-head', h('span', 'ail-ic', icon), h('span', 'ail-title', s.title || s.name || s.project), timerEl), s),
        h('div', 'ail-meta', [toolName, s.project !== (s.title || s.name) ? s.project : null, s.model].filter(Boolean).join(' · ')),
        stepEl,
      ];
      if (s.lastInputTokens != null && s.contextWindow) {
        const pct = Math.min(100, (s.lastInputTokens / s.contextWindow) * 100);
        const fill = h('i');
        fill.style.width = pct + '%';
        fill.style.background = pct >= 80 ? '#ef4444' : pct >= 60 ? '#f59e0b' : color;
        kids.push(h('div', 'ail-ctx', h('span', null, 'Context'), h('div', 'ail-bar', fill), h('b', null, Math.round(pct) + '%'), h('small', null, big(s.lastInputTokens) + ' / ' + big(s.contextWindow))));
      }
      const facts = [
        s.costUsd != null ? ['Cost', '$' + Number(s.costUsd).toFixed(2)] : null,
        s.linesAdded != null ? ['Lines', '+' + s.linesAdded + ' −' + (s.linesRemoved ?? 0)] : null,
        s.totalTokens != null ? ['Tokens', big(s.totalTokens)] : null,
      ].filter(Boolean);
      if (facts.length) kids.push(h('div', 'ail-facts', facts.map(([k, v]) => h('div', 'ail-fact', h('span', null, k), h('b', null, v)))));
      if (s.permission) {
        const p = s.permission;
        const decide = (d) => api('/claude/decide?id=' + p.id + '&d=' + d).then(() => { buzz('0,15'); toast(d === 'allow' ? 'Allowed' : 'Denied', d === 'allow' ? 'ok' : 'err'); }).catch(() => toast('The PC did not answer', 'err'));
        const allow = h('button', 'ail-allow', 'Allow'), deny = h('button', 'ail-deny', 'Deny');
        allow.addEventListener('click', () => decide('allow'));
        deny.addEventListener('click', () => decide('deny'));
        kids.splice(2, kids.length - 2, h('div', 'ail-perm', h('div', 'ail-perm-t', '⚠ Wants to use ' + p.tool), h('code', 'ail-perm-s', p.summary), h('div', 'ail-perm-b', deny, allow)));
        box.classList.add('ail-waiting');
      }
      stage.replaceChildren(...kids);
      chips.replaceChildren(...all.slice(0, 7).map((o) => {
        const c = h('span', 'ail-chip ' + o.status + (o.id === s.id ? ' on' : ''), h('i'), tool(o.tool)[0] + ' ' + (o.title || o.name || o.project));
        c.addEventListener('click', () => { pick = o.id; draw(); });
        return c;
      }));
      if (all.length > 1 && !s.permission) stage.append(h('div', 'ail-pos', (all.indexOf(s) + 1) + ' / ' + all.length + ' · swipe ↕'));
    };
    return {
      update(kind) {
        if (kind === 'tick') { if (timerEl && cur && cur.status !== 'idle') timerEl.textContent = mmss(Date.now() - cur.since); return; }
        draw();
      },
    };
  },
};

// ---------------------------------------------------------------- today
W['ai-today'] = {
  needs: [],
  create(box) {
    box.classList.add('w-aitoday');
    const histBtn = h('button', 'ait-hist', 'History ›');
    histBtn.addEventListener('click', openHistory);
    const head = h('div', 'ait-head', h('span', 's-label', 'Today'), h('span', 'ait-total'), histBtn);
    const legend = h('div', 'ait-legend'), bars = h('div', 'ait-bars'), foot = h('div', 'ait-foot');
    box.append(head, legend, bars, foot);
    const draw = () => {
      const tools = (aiData?.today || []).filter((t) => shows(t.tool, 'chart'));
      const nowH = new Date().getHours();
      const sum = (t) => t.input + t.output;
      head.children[1].textContent = big(tools.reduce((a, t) => a + sum(t), 0)) + ' tokens';
      legend.replaceChildren(...tools.map((t) => { const [, nm, c] = tool(t.tool); const e = h('span', 'ait-key', h('i'), nm + ' ' + big(sum(t)), h('small', null, ' +' + big(t.cacheRead) + ' cached')); e.firstChild.style.background = c; return e; }));
      const per = Array.from({ length: 24 }, (_, i) => i > nowH ? tools.map(() => 0) : tools.map((t) => (t.hours || [])[i] || 0));
      const max = Math.max(1, ...per.map((v) => v.reduce((a, b) => a + b, 0)));
      bars.replaceChildren(...per.map((v, i) => {
        const col = h('div', 'ait-col' + (i === nowH ? ' now' : i > nowH ? ' later' : ''));
        v.forEach((n, k) => { if (!n) return; const seg = h('i'); seg.style.height = (n / max) * 100 + '%'; seg.style.background = tool(tools[k].tool)[2]; col.append(seg); });
        col.title = i + ':00';
        return col;
      }));
      const totals = per.map((v) => v.reduce((a, b) => a + b, 0));
      const peak = totals.indexOf(Math.max(...totals));
      const active = totals.filter((n) => n > 0).length;
      foot.replaceChildren(h('span', null, '00:00'), h('span', null, tools.length && totals[peak] ? 'busiest ' + peak + ':00 · ' + active + ' active hour' + (active === 1 ? '' : 's') : 'nothing yet today'), h('span', null, '24:00'));
    };
    const stop = useAi(draw);
    return { update() {}, destroy: stop };
  },
};

// ---------------------------------------------------------------- local AI
const AI_PROC = /ollama|comfy|python|whisper|jevil|kokoro|lm ?studio|llama|kobold|vllm|stable|forge|invoke/i;
W['ai-local'] = {
  needs: ['state'],
  create(box) {
    box.classList.add('w-ailocal');
    const row = h('div', 'all-row');
    box.append(row);
    let gpu = [], alive = true;
    const loadGpu = async () => { if (!alive) return; try { gpu = await api('/jevil/gpu'); draw(); } catch (_) {} setTimeout(loadGpu, 5000); };
    const draw = () => {
      const items = [];
      const loc = aiData?.local || {};
      for (const m of loc.ollama?.models || []) {
        const mins = m.expiresAt ? Math.round((Date.parse(m.expiresAt) - Date.now()) / 60000) : null;
        items.push(h('div', 'all-item on', h('span', 'all-ic', '🦙'), h('b', null, m.name), h('span', null, (m.vramMb / 1024).toFixed(1) + ' GB' + (mins > 0 ? ' · ' + mins + ' min left' : ''))));
      }
      if (loc.comfy) items.push(h('div', 'all-item' + (loc.comfy.running ? ' on' : ''), h('span', 'all-ic', '🎨'), h('b', null, 'ComfyUI'), h('span', null, loc.comfy.running ? 'rendering' + (loc.comfy.pending ? ' · ' + loc.comfy.pending + ' queued' : '') : 'idle')));
      for (const g of gpu.filter((a) => AI_PROC.test(a.name)).filter((a) => !(loc.ollama && /ollama/i.test(a.name)))) {
        items.push(h('div', 'all-item', h('span', 'all-ic', '⚙'), h('b', null, g.name), h('span', null, g.mb >= 1024 ? (g.mb / 1024).toFixed(1) + ' GB' : g.mb + ' MB')));
      }
      const gp = D.state?.pc?.gpu;
      const free = gp?.vramTotal ? Math.max(0, gp.vramTotal - (gp.vramUsed || 0)) : null;
      if (!items.length) items.push(h('div', 'all-item idle', h('span', 'all-ic', '◌'), h('b', null, 'No local AI running')));
      if (free != null) items.push(h('div', 'all-free', h('b', null, free.toFixed(1) + ' GB'), ' VRAM free'));
      row.replaceChildren(...items);
    };
    const stop = useAi(draw);
    loadGpu();
    return { update() { draw(); }, destroy() { alive = false; stop(); } };
  },
};


// ---------------------------------------------------------------- history
const fmtMoney = (n) => '$' + (n >= 1000 ? (n / 1000).toFixed(1) + 'k' : n >= 100 ? Math.round(n) : n.toFixed(2));
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const niceDay = (d) => +d.slice(8, 10) + ' ' + MONTHS[+d.slice(5, 7) - 1];
// tap a session's title: its terminal comes to the front on the PC
function tapToFocus(el, s) {
  el.addEventListener('click', async () => {
    const ok = await focusTitled(s.title || s.name).catch(() => false);
    el.classList.add(ok ? 'ok' : 'miss');
    setTimeout(() => el.classList.remove('ok', 'miss'), 600);
  });
  return el;
}

// the usage history opens over the AI page (it used to be a page of its own)
function openHistory() {
  const box = h('div', 'aih-in');
  const { el } = sheet('', box);
  el.classList.add('jx-wide');
  const w = W['ai-history'].create(box, { o: {} });
  w?.update?.();
}

W['ai-history'] = {
  needs: [],
  create(box) {
    box.classList.add('w-aihist');
    let range = 'month', alive = true, data = null, prev = null;
    const tabs = h('div', 'aih-tabs');
    const head = h('div', 'aih-head', h('span', 's-label', 'AI usage history'), tabs);
    const stats = h('div', 'aih-stats'), chart = h('div', 'aih-chart'), prompts = h('div', 'aih-prompts'), axis = h('div', 'aih-axis'), side = h('div', 'aih-side'), foot = h('div', 'aih-foot');
    box.append(head, stats, h('div', 'aih-body', h('div', 'aih-main', chart, prompts, axis), side), foot);
    const draw = () => {
      tabs.replaceChildren(...[['month', 'This month'], ['6m', '6 months'], ['all', 'Lifetime']].map(([k, n]) => {
        const b = h('button', 'aih-tab' + (k === range ? ' on' : ''), n);
        b.addEventListener('click', () => { range = k; data = null; draw(); load(); });
        return b;
      }));
      if (!data) { stats.replaceChildren(h('div', 'empty', 'Reading history…')); chart.replaceChildren(); axis.replaceChildren(); side.replaceChildren(); foot.replaceChildren(); return; }
      if (!data.ready) { stats.replaceChildren(h('div', 'empty', 'Building your history for the first time…')); return; }
      const tools = data.tools.filter((t) => shows(t.tool, 'chart'));
      const sum = (k) => tools.reduce((a, t) => a + (t[k] || 0), 0);
      const tokens = sum('tokens'), cost = sum('cost');
      const stat = (label, value, sub) => h('div', 'aih-stat', h('span', null, label), h('b', null, value), sub ? h('small', null, sub) : null);
      let vs = null;
      if (range === 'month' && prev) {
        const lastKey = prev.buckets.length >= 2 ? prev.buckets[prev.buckets.length - 2] : null;
        const last = lastKey ? Object.entries(lastKey.tools).filter(([t]) => shows(t, 'chart')).reduce((a, [, x]) => a + x.tokens, 0) : 0;
        if (last) vs = (tokens >= last ? '▲ ' : '▼ ') + Math.round(Math.abs(tokens / last - 1) * 100) + '% vs ' + MONTHS[+lastKey.key.slice(5, 7) - 1];
      }
      stats.replaceChildren(
        stat('Tokens', big(tokens), vs || (big(sum('cacheRead')) + ' cache reads')),
        stat('≈ API value', fmtMoney(cost), 'at API rates'),
        stat('Messages', big(sum('messages'))),
        stat('Active days', String(data.activeDays), data.longestStreak > 1 ? 'longest streak ' + data.longestStreak : null),
        ...(data.antigravityPrompts ? [stat('Antigravity', String(data.antigravityPrompts), 'prompts')] : []));
      // bars: days of this month, or months
      let keys = data.buckets.map((b) => b.key);
      if (!data.byMonth) {
        const [y, m] = data.today.split('-').map(Number);
        const n = new Date(y, m, 0).getDate();
        keys = Array.from({ length: n }, (_, i) => data.today.slice(0, 8) + String(i + 1).padStart(2, '0'));
      }
      const by = new Map(data.buckets.map((b) => [b.key, b.tools]));
      const totals = keys.map((k) => Object.entries(by.get(k) || {}).filter(([t]) => shows(t, 'chart')).reduce((a, [, x]) => a + x.tokens, 0));
      const max = Math.max(1, ...totals);
      chart.replaceChildren(...keys.map((k, i) => {
        const col = h('div', 'aih-col' + (k === data.today || k === data.today.slice(0, 7) ? ' now' : '') + (k > data.today ? ' future' : ''));
        for (const [t, x] of Object.entries(by.get(k) || {})) {
          if (!shows(t, 'chart') || !x.tokens) continue;
          const seg = h('i'); seg.style.height = (x.tokens / max) * 100 + '%'; seg.style.background = tool(t)[2]; col.append(seg);
        }
        col.title = k + ' · ' + big(totals[i]);
        return col;
      }));
      const pb = data.promptBuckets || {};
      const pmax = Math.max(0, ...keys.map((k) => pb[k] || 0));
      prompts.replaceChildren();
      if (pmax && shows('antigravity', 'chart')) {
        const [ic, nm, pc] = tool('antigravity');
        prompts.append(h('span', 'aih-pl', ic + ' ' + nm), ...keys.map((k) => { const n = pb[k] || 0; const c = h('div', 'aih-pc'); const i = h('i'); i.style.height = (n / pmax) * 100 + '%'; i.style.background = pc; c.append(i); c.title = k + ' · ' + n + ' prompts'; return c; }));
      }
      const lab = (k) => data.byMonth ? MONTHS[+k.slice(5, 7) - 1] + (range === 'all' && keys.length > 12 ? " '" + k.slice(2, 4) : '') : +k.slice(8, 10);
      axis.replaceChildren(...keys.map((k, i) => h('span', null, !data.byMonth && i % 5 && i !== keys.length - 1 ? '' : lab(k))));
      const list = (title, rows) => h('div', 'aih-list', h('div', 'aih-lt', title), ...rows.slice(0, 4).map((r) => h('div', 'aih-row', h('span', null, r.name), h('b', null, big(r.tokens)))));
      side.replaceChildren(
        h('div', 'aih-list', h('div', 'aih-lt', 'By tool'), ...tools.map((t) => { const [ic, nm, c] = tool(t.tool); const r = h('div', 'aih-row', h('span', null, ic + ' ' + nm), h('b', null, big(t.tokens) + (t.cost ? ' · ' + fmtMoney(t.cost) : ''))); r.firstChild.style.color = c; return r; })),
        list('Models', data.models), list('Sessions', data.sessionsByTitle || []));
      const peaks = Object.entries(data.limitPeaks || {});
      const maxPeak = {};
      for (const [, p] of peaks) for (const [k, v] of Object.entries(p)) maxPeak[k] = Math.max(maxPeak[k] || 0, v);
      foot.replaceChildren(
        h('span', null, data.busiest ? 'Busiest day ' + niceDay(data.busiest.day) + ' · ' + big(data.busiest.tokens) : ''),
        h('span', null, Object.keys(maxPeak).length ? 'Limit peaks: ' + Object.entries(maxPeak).map(([k, v]) => k.replace('/', ' ') + ' ' + Math.round(v) + '%').join(' · ') : ''),
        h('span', null, data.firstDay ? 'History since ' + niceDay(data.firstDay) + ' ' + data.firstDay.slice(0, 4) : ''));
    };
    const load = async () => {
      const want = range;
      try {
        const [d, p] = await Promise.all([api('/jevil/history?range=' + want), want === 'month' ? api('/jevil/history?range=6m') : Promise.resolve(null)]);
        if (want !== range || !alive) return;
        data = d; prev = p; draw();
      } catch (_) {}
    };
    draw(); load();
    const timer = setInterval(() => { if (alive) load(); }, 120_000);
    return { update() {}, destroy() { alive = false; clearInterval(timer); } };
  },
};