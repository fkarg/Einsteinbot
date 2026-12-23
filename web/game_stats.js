// Games list and per-game statistics pages. The map inspector (map_viewer.js) owns routing and
// exposes `window.inspector`; this file registers `window.statsPages`, including `liveTable`, the
// game-at-a-moment table both the Game stats cursor and the map inspector's seeker show.
(() => {
  const $ = id => document.getElementById(id), tip = $('tip');
  const I = () => window.inspector;
  const api = async path => { const r = await fetch(path, {cache: 'no-store'}); const d = await r.json(); if (!r.ok || d.error) throw new Error(d.error || r.statusText); return d; };
  const num = v => v != null && Number.isFinite(Number(v));
  const fmt = (v, n = 1) => num(v) ? Number(v).toFixed(n) : '—';
  const pct = v => !num(v) ? '—' : v > 0 && v < 0.01 ? `${(100 * v).toFixed(1)}%` : `${(100 * v).toFixed(0)}%`;
  const clock = ms => { if (!num(ms)) return '—'; const s = Math.round(ms / 1000); return s >= 3600 ? `${Math.floor(s / 3600)}h${String(Math.floor(s % 3600 / 60)).padStart(2, '0')}` : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; };
  const clockT = ms => { if (!num(ms)) return '—'; const s = Math.max(0, ms) / 1000; return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, '0')}`; };
  const secs = ms => num(ms) ? `${(ms / 1000).toFixed(1)} s` : '—';
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); for (const [k, v] of Object.entries(props)) { if (v == null) continue; if (k === 'style') e.style.cssText = v; else if (k.startsWith('on')) e.addEventListener(k.slice(2), v); else e[k] = v; } e.append(...kids.filter(k => k != null && k !== false).map(k => k instanceof Node ? k : String(k))); return e; };
  const fill = (node, ...kids) => node.replaceChildren(...kids.filter(k => k != null && k !== false));
  const colors = ['#54c8ff', '#ffb45c', '#b791ff', '#7de3a1', '#ff7899', '#e8d96d', '#88a7ff', '#ffa1dc'];
  const playerColor = id => colors[Number(id) % colors.length];
  const date = ms => new Date(ms).toLocaleString(undefined, {month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'});
  const short = rev => rev ? String(rev).slice(0, 8) : '—';

  // ---- Shot fates (stats.rs `Fate`): what became of every deliberate launch ----
  const FATES = [
    ['hits', 'hit a player', '#ff4d6a', 'Ended at another player: a kill (the victim respawned) or a hit whose respawn was not seen.'],
    ['self_hits', 'hit itself', '#ff9dcf', 'Ended at the shooter.'],
    ['planet', 'hit a planet', '#ffb347', 'Ended on a planet surface (or anywhere else inside the field).'],
    ['escaped', 'left the field', '#dfe6f0', 'Ended beyond the battlefield margin.'],
    ['limit', 'trace limit', '#b98cff', 'Stopped after 2000 samples.'],
    ['evicted', 'evicted (16-slot ring)', '#4aa3df', 'Never ended: the shooter launched its 16th next shot while this one still flew, and the new launch took its slot.'],
    ['lost_on_death', 'lost: shooter died', '#9b7bff', 'Never ended: the shooter was killed, and the 10 debris particles of its death took the next 10 slots of its 16-slot ring, ending the oldest of its shots still in flight.'],
    ['end_card', 'stopped by the end card', '#6a7a92', 'Never ended: still flying (or launched) when the end card froze the simulation; the next map cleared it.'],
    ['left', 'shooter left', '#46536a', 'Never ended: the shooter disconnected.'],
    ['in_flight', 'in flight at capture end', '#323d4e', 'The capture stopped while it flew.'],
  ];
  const FATE_KEY = FATES.map(f => f[0]), FATE_COLOR = FATES.map(f => f[2]), FATE_LABEL = FATES.map(f => f[1]);
  const ENDED = 5; // fates below this ended with a ShotFin
  const S = {launch: 0, end: 1, player: 2, v: 3, angle: 4, fate: 5, samples: 6, begin: 7, fin: 8, victim: 9, energy: 10};
  const lostOf = p => (p.evicted || 0) + (p.lost_on_death || 0) + (p.end_card || 0) + (p.left || 0) + (p.in_flight || 0);
  const lostTitle = p => FATES.slice(ENDED).filter(([k]) => p[k]).map(([k, label]) => `${label}: ${p[k]}`).join(' · ') || 'none';

  function showTip(e, lines) {
    tip.replaceChildren(...lines.map((t, k) => el('div', k ? {} : {style: 'font-weight:600'}, t)));
    tip.style.display = 'block'; tip.style.left = `${Math.min(e.clientX + 14, innerWidth - 350)}px`; tip.style.top = `${Math.min(e.clientY + 14, innerHeight - 140)}px`;
  }
  const hideTip = () => { tip.style.display = 'none'; };

  // ---- The game at time t (ms since the capture's first event) ----
  // Per player: launches, resolved shots (ended or gone by t), hits, lost, in flight, kills, deaths, current streak and
  // modelled energy; `w*` count the trailing window (shots resolved / kills within it).
  function statsAt(stats, t, win = 30000) {
    const out = new Map(), P = id => { if (!out.has(id)) out.set(id, {id, shots: 0, resolved: 0, hits: 0, lost: 0, inFlight: 0, kills: 0, deaths: 0, wResolved: 0, wHits: 0, wKills: 0, wDeaths: 0, wShots: 0, streak: 0, energy: null}); return out.get(id); };
    for (const s of stats.shots || []) {
      if (s[S.launch] > t) break;
      const p = P(s[S.player]); p.shots++; if (s[S.launch] >= t - win) p.wShots++;
      const end = s[S.end]; if (end == null || end > t) { p.inFlight++; continue; }
      p.resolved++; const hit = s[S.fate] === 0; if (hit) p.hits++; if (s[S.fate] >= ENDED) p.lost++;
      if (end >= t - win) { p.wResolved++; if (hit) p.wHits++; }
    }
    for (const k of stats.kills || []) {
      if (k[0] > t) break;
      const killer = P(k[1]), victim = P(k[2]);
      if (k[1] !== k[2]) { killer.kills++; killer.streak++; if (k[0] >= t - win) killer.wKills++; }
      victim.deaths++; victim.streak = 0; if (k[0] >= t - win) victim.wDeaths++;
    }
    const e = stats.energy || {}, series = e.series || {}, step = e.step_ms || 1000, i = Math.max(0, Math.floor(t / step));
    for (const [id, values] of Object.entries(series)) { const v = values[Math.min(values.length - 1, i)]; if (v != null) P(Number(id)).energy = v; }
    return out;
  }
  // A compact table of the game at t: so far and in the trailing window, coloured by how the window compares with the
  // game so far (green better, red worse). `opts`: {win, onWin, extra: [lines], title}.
  function liveTable(stats, t, opts = {}) {
    const win = opts.win || 30000, at = statsAt(stats, t, win), dur = stats.duration_ms || 1;
    const byId = new Map(stats.players.map(p => [p.id, p]));
    const minutesSoFar = p => Math.max(1 / 60, (t - Math.max(0, p?.first_ms ?? 0)) / 60000), winMin = Math.max(1 / 60, Math.min(win, t) / 60000);
    const rel = (now, base, higherIsBetter = true) => { if (!num(now) || !num(base) || base === 0) return ''; const r = now / base; return (higherIsBetter ? r > 1.15 : r < 0.87) ? 'pos' : (higherIsBetter ? r < 0.87 : r > 1.15) ? 'neg' : ''; };
    const shooters = stats.players.filter(p => p.ours || p.shots > 0), quiet = stats.players.filter(p => !p.ours && !(p.shots > 0) && (p.deaths || p.kills));
    const row = (label, list, cls, color) => {
      const a = list.map(p => at.get(p.id) || {}), sum = k => a.reduce((s, x) => s + (x[k] || 0), 0), mins = Math.max(...list.map(minutesSoFar));
      const kpm = sum('kills') / mins / (list.length || 1), wkpm = sum('wKills') / winMin / (list.length || 1);
      const acc = sum('resolved') ? sum('hits') / sum('resolved') : null, wacc = sum('wResolved') ? sum('wHits') / sum('wResolved') : null;
      const energy = list.length === 1 ? a[0].energy : null, final = list.length === 1 ? list[0] : null;
      const cells = [
        el('td', {title: list.length > 1 ? list.map(p => p.name || `player ${p.id}`).join(', ') : ''}, color ? el('i', {className: 'dot', style: `background:${color}`}) : null, label),
        el('td', {}, String(sum('kills'))), el('td', {}, String(sum('deaths'))),
        el('td', {title: final ? `whole game: ${fmt(final.kills_per_min, 1)}` : ''}, fmt(kpm, 1)),
        el('td', {className: rel(wkpm, kpm), title: `${sum('wKills')} kills in the last ${win / 1000} s`}, fmt(wkpm, 1)),
        el('td', {title: final ? `whole game: ${pct(final.accuracy)}` : `${sum('hits')} of ${sum('resolved')} resolved`}, pct(acc)),
        el('td', {className: rel(wacc, acc), title: `${sum('wHits')} hits of ${sum('wResolved')} shots resolved in the last ${win / 1000} s`}, pct(wacc)),
        el('td', {title: energy != null ? 'modelled from the upstream rules, exact at our own reports' : ''}, energy == null ? '—' : fmt(energy, 0)),
        el('td', {title: 'launched and not yet resolved'}, String(sum('inFlight'))),
        el('td', {title: 'launches without an end so far (evicted, lost on death, end card, left)'}, String(sum('lost'))),
        el('td', {title: 'kills since its last death'}, list.length === 1 ? String(a[0].streak || 0) : ''),
      ];
      return el('tr', {className: cls || ''}, ...cells);
    };
    const t1 = el('table', {className: 'table live'});
    const HEAD = [['', ''], ['K', 'kills so far'], ['D', 'deaths so far'], ['k/min', 'kills per minute so far'], ['now', `kills per minute in the last ${win / 1000} s; green: better than the game so far, red: worse`], ['acc', 'hits / shots resolved so far'], ['now', `hits / shots resolved in the last ${win / 1000} s; green: better than the game so far, red: worse`], ['E', 'energy now (modelled)'], ['air', 'launched and not yet resolved'], ['lost', 'launches without an end so far'], ['strk', 'kills since its last death']];
    t1.append(el('tr', {}, ...HEAD.map(([h, title]) => el('th', {title}, h))));
    const ours = shooters.filter(p => p.ours), others = shooters.filter(p => !p.ours);
    for (const p of ours) t1.append(row(p.name || `player ${p.id}`, [p], 'ours', playerColor(p.id)));
    if (ours.length > 1) t1.append(row('our bots', ours, 'team'));
    for (const p of others) t1.append(row(`player ${p.id}`, [p], '', playerColor(p.id)));
    if (quiet.length) t1.append(row(`${quiet.length} non-shooting`, quiet, 'muted'));
    if (opts.bare) return el('div', {className: 'livebox'}, t1);
    const winSel = el('select', {title: 'Trailing window', onchange: e => opts.onWin?.(Number(e.target.value))}, ...[10000, 30000, 60000].map(v => el('option', {value: v, selected: v === win}, `${v / 1000} s`)));
    const head = el('div', {className: 'livehead'}, el('b', {}, `${opts.title || 'Game at'} ${clockT(t)}`), el('span', {className: 'note'}, ` of ${clock(dur)} · ${pct(t / dur)} through`), ...(opts.extra || []).map(x => el('span', {className: 'note'}, ` · ${x}`)), el('span', {style: 'flex:1'}), el('label', {className: 'note'}, 'window ', winSel));
    return el('div', {className: 'livebox'}, head, t1);
  }
  // Interval packing: a sub-row per shot so overlapping flights of one player do not cover each other.
  function packRows(list, maxRows) {
    const ends = [], rows = new Array(list.length);
    list.forEach((s, i) => { const a = s[S.launch], b = s[S.end] ?? a; let r = ends.findIndex(e => e <= a); if (r < 0) { r = ends.length < maxRows ? ends.length : ends.indexOf(Math.min(...ends)); } ends[r] = b; rows[i] = r; });
    return {rows, count: Math.max(1, ends.length)};
  }

  // ---- A small canvas chart: lines (optionally stepped), scatter dots or stacked bins; shared time cursor ----
  const timeCharts = new Set();
  let cursor = {t: null, pinned: false}, cursorListeners = [];
  function setCursor(t, pinned = cursor.pinned) { cursor = {t, pinned}; for (const cv of timeCharts) if (cv.isConnected && cv.offsetParent) drawChart(cv); drawLanes(); for (const f of cursorListeners) f(); }
  function chart(cv, cfg) {
    cv._chart = cfg; if (cfg.time) timeCharts.add(cv);
    if (!cv._wired) {
      cv._wired = true;
      cv.addEventListener('mousemove', e => { const c = cv._chart; if (!c?._geom) return; const r = cv.getBoundingClientRect(), px = e.clientX - r.left; if (c.time && !cursor.pinned) setCursor(c._geom.invX(px) * 1000, false); else { c._hover = px; drawChart(cv); } const lines = c._readout?.(px, e.clientY - r.top); if (lines?.length) showTip(e, lines); else hideTip(); });
      cv.addEventListener('mouseleave', () => { if (cv._chart) { cv._chart._hover = null; drawChart(cv); } hideTip(); });
      cv.addEventListener('click', e => { const c = cv._chart; if (!c?._geom) return; const r = cv.getBoundingClientRect(), x = c._geom.invX(e.clientX - r.left); if (c.onClick) c.onClick(x, e); else if (c.time) setCursor(x * 1000, !(cursor.pinned && Math.abs(cursor.t - x * 1000) < 300)); });
    }
    drawChart(cv);
  }
  function drawChart(cv) {
    const cfg = cv._chart, h = cfg.height || 210, dpr = devicePixelRatio || 1, w = cv.getBoundingClientRect().width || 600;
    cv.style.height = `${h}px`; cv.width = Math.round(w * dpr); cv.height = Math.round(h * dpr);
    const c = cv.getContext('2d'); c.setTransform(dpr, 0, 0, dpr, 0, 0); c.font = '10px ui-monospace,monospace';
    const L = 44, R = 10, T = 8, B = 20, series = (cfg.series || []).filter(s => s.points.length), stacks = cfg.stacks || [];
    const xs = [...series.flatMap(s => s.points.map(p => p[0])), ...stacks.flatMap(b => [b.x0, b.x1])], ys = [...series.flatMap(s => s.points.map(p => p[1])).filter(Number.isFinite), ...stacks.map(b => b.parts.reduce((a, p) => a + p[0], 0))];
    if (!xs.length || !ys.length) { c.fillStyle = '#6e7d91'; c.fillText(cfg.empty || 'no data', L, h / 2); cfg._geom = null; return; }
    let x0 = cfg.xMin ?? Math.min(...xs), x1 = cfg.xMax ?? Math.max(...xs); if (x1 === x0) x1 = x0 + 1;
    let y0 = cfg.yMin ?? Math.min(...ys), y1 = cfg.yMax ?? Math.max(...ys, ...(cfg.hlines || []).map(l => l.y)) * 1.05; if (y1 <= y0) y1 = y0 + 1;
    const X = x => L + (x - x0) / (x1 - x0) * (w - L - R), Y = y => h - B - (y - y0) / (y1 - y0) * (h - T - B);
    cfg._geom = {X, Y, invX: px => x0 + (px - L) / (w - L - R) * (x1 - x0)};
    c.strokeStyle = '#1c2735'; c.fillStyle = '#7d8ea5'; c.lineWidth = 1;
    for (let k = 0; k <= 4; k++) { const v = y0 + (y1 - y0) * k / 4, y = Y(v); c.beginPath(); c.moveTo(L, y); c.lineTo(w - R, y); c.stroke(); c.textAlign = 'right'; c.fillText((cfg.yFmt || (v => fmt(v, v < 10 ? 1 : 0)))(v), L - 4, y + 3); }
    c.textAlign = 'center';
    for (let k = 0; k <= 5; k++) { const v = x0 + (x1 - x0) * k / 5; c.fillText((cfg.xFmt || (v => fmt(v, 0)))(v), Math.max(L + 12, Math.min(w - R - 14, X(v))), h - 6); }
    c.textAlign = 'left';
    for (const b of stacks) { let y = 0; for (const [n, color] of b.parts) { if (!(n > 0)) continue; c.fillStyle = color; c.fillRect(X(b.x0) + .5, Y(y + n), Math.max(1, X(b.x1) - X(b.x0) - 1), Y(y) - Y(y + n)); y += n; } }
    for (const l of cfg.hlines || []) { c.strokeStyle = l.color || '#8799af'; c.setLineDash([4, 4]); c.beginPath(); c.moveTo(L, Y(l.y)); c.lineTo(w - R, Y(l.y)); c.stroke(); c.setLineDash([]); if (l.label) { c.fillStyle = l.color || '#8799af'; c.fillText(l.label, L + 4, Y(l.y) - 3); } }
    for (const s of series) {
      if (s.dots) { for (const p of s.points) { c.beginPath(); c.arc(X(p[0]), Y(p[1]), p[3] || 3, 0, 7); c.fillStyle = p[2] || s.color; c.globalAlpha = .85; c.fill(); c.globalAlpha = 1; } continue; }
      c.strokeStyle = s.color; c.lineWidth = s.width || 1.6; c.setLineDash(s.dash || []); c.globalAlpha = s.alpha || 1; c.beginPath(); let prev = null;
      for (const p of s.points) { if (!Number.isFinite(p[1])) { prev = null; continue; } const x = X(p[0]), y = Y(p[1]); if (!prev) c.moveTo(x, y); else if (s.step) { c.lineTo(x, prev[1]); c.lineTo(x, y); } else c.lineTo(x, y); prev = [x, y]; }
      c.stroke(); c.setLineDash([]); c.globalAlpha = 1;
    }
    const cx = cfg.time && cursor.t != null ? X(cursor.t / 1000) : cfg._hover;
    if (cx != null && cx >= L && cx <= w - R) { c.strokeStyle = cursor.pinned && cfg.time ? '#ffe27a' : '#ffe27a77'; c.lineWidth = cursor.pinned && cfg.time ? 1.5 : 1; c.beginPath(); c.moveTo(cx, T); c.lineTo(cx, h - B); c.stroke(); }
    cfg._readout = cfg.readout ? (px, py) => cfg.readout(cfg._geom.invX(px), px, py) : (px => {
      const x = cfg._geom.invX(px), lines = [(cfg.xFmt || (v => fmt(v, 0)))(x)];
      const bin = stacks.find(b => b.x0 <= x && x < b.x1); if (bin) for (const [n, , label] of bin.parts) if (n > 0) lines.push(`${label}: ${n}`);
      for (const s of series) { if (s.dots) continue; let best = null; for (const p of s.points) if (p[0] <= x) best = p; else break; if (best && Number.isFinite(best[1])) lines.push(`${s.label}: ${(cfg.yFmt || (v => fmt(v, 1)))(best[1])}`); }
      return lines;
    });
  }
  function legend(node, items) { node.replaceChildren(...items.map(([label, color, dash, title]) => el('span', {title}, el('i', {style: `background:${dash ? 'transparent' : color};${dash ? `border:1px dashed ${color};` : ''}`}), label))); }
  // A stacked horizontal bar; segments [key, count, color, label]. Click handler receives the key.
  function hbar(segments, total, onClick) {
    const bar = el('div', {className: 'hbar'});
    for (const [key, n, color, label] of segments) { if (!(n > 0)) continue; const seg = el('i', {style: `width:${100 * n / total}%;background:${color};${onClick ? 'cursor:pointer' : ''}`, title: `${label}: ${n} (${pct(n / total)})`}); if (onClick) seg.addEventListener('click', () => onClick(key)); bar.append(seg); }
    return bar;
  }
  function table(headers, rows, opts = {}) {
    const t = el('table', {className: `table ${opts.className || ''}`}), head = el('tr');
    headers.forEach((h, i) => { const label = Array.isArray(h) ? h[0] : h, th = el('th', {title: Array.isArray(h) ? h[1] : ''}, label + (opts.sort?.col === i ? (opts.sort.dir > 0 ? ' ▲' : ' ▼') : '')); if (opts.onSort) { th.style.cursor = 'pointer'; th.addEventListener('click', () => opts.onSort(i)); } head.append(th); });
    t.append(el('thead', {}, head));
    const body = el('tbody');
    for (const r of rows) { const tr = el('tr', {className: r.className || ''}); for (const cell of r.cells) tr.append(cell instanceof Node && cell.tagName === 'TD' ? cell : el('td', {}, cell)); if (r.onclick) { tr.classList.add('row'); tr.addEventListener('click', r.onclick); } if (r.title) tr.title = r.title; body.append(tr); }
    t.append(body);
    return t;
  }
  const card = (label, value, sub, cls = '', title = '') => el('div', {className: `card ${cls}`, title}, el('small', {}, label), el('b', {}, value), sub ? el('span', {}, sub) : null);

  // ---- Games list ----
  let overview = [], pollTimer = null, sort = {col: 0, dir: -1}, collapsed = new Set(), expanded = new Set();
  const G = r => r.game || {};
  const minutes = r => (G(r).duration_ms || 0) / 60000;
  const isStub = r => !r.pending && (G(r).duration_ms == null || G(r).duration_ms < 20000 || (G(r).all_shots ?? 0) < 10);
  const kpm = r => G(r).kills_per_min_per_bot;
  const dpm = r => minutes(r) > 0 && G(r).bots ? G(r).deaths / minutes(r) / G(r).bots : null;
  // The kind of game: how many of our bots, rivals (players that aim) and targets (never fire, or at random) were in it.
  // Kill rate, accuracy and losses depend on it far more than on how well a bot played, so only games of one kind compare.
  const many = n => n > 3 ? '4+' : n ? '1–3' : '';
  // Servers regenerate energy at about 2 to 3 or at 4 per second; the fast ones allow far more shots.
  const kindOf = r => !r.game ? '' : `${G(r).bots} ${G(r).shots && !G(r).aiming ? 'not aiming' : 'ours'}${G(r).rivals ? `, ${G(r).rivals} rival${G(r).rivals === 1 ? '' : 's'}` : ''}${G(r).targets ? `, ${many(G(r).targets)} targets` : ''}${G(r).rivals || G(r).targets ? '' : ' alone'}${G(r).energy_rate > 3.25 ? ', fast energy' : ''}`;
  const alone = r => !G(r).rivals && !G(r).targets;
  // Among our own bots every kill is also a death of ours: K/D is about 1 whatever they do.
  const kd = r => G(r).deaths > 0 && !alone(r) ? G(r).kills / G(r).deaths : null;
  const rivalKpm = r => G(r).rivals && minutes(r) ? G(r).rival_kills / minutes(r) / G(r).rivals : null;
  const lostShare = r => G(r).shots ? G(r).no_end / G(r).shots : null;
  const missing = r => r.last?.accuracy?.missing_planets;
  const TREND = {kpm: [kpm, v => fmt(v, 1)], accuracy: [r => G(r).accuracy, pct], kd: [kd, v => fmt(v, 2)], dpm: [dpm, v => fmt(v, 1)], lost: [lostShare, pct], cap: [r => G(r).cap_share, pct], missing: [missing, v => fmt(v, 0)]};

  function shownRows() {
    const game = $('sessionGame').value; return scopedRows().filter(r => !game || kindOf(r) === game);
  }
  // The shown games before the filter on the kind of game: colours compare against these.
  function scopedRows() {
    const kind = $('sessionKind').value, rev = $('sessionRevision').value;
    return overview.filter(r => (kind === 'history' ? r.kind === 'scenario' : r.latest_revision && (kind === 'all' || r.kind === kind))
      && (!rev || short(r.revision) === rev) && !($('hideShort').checked && isStub(r)));
  }
  async function loadSessions() {
    clearTimeout(pollTimer);
    try {
      const data = await api('/api/overview'); overview = data.captures;
      $('sessionPending').textContent = data.pending ? `computing statistics for ${data.pending} older capture${data.pending === 1 ? '' : 's'}…` : '';
      if (data.pending && !$('sessions').hidden) pollTimer = setTimeout(loadSessions, 1500);
      fillRevisions(); renderSessions();
    } catch (e) { $('sessionPending').textContent = e.message; }
  }
  let revOrder = [];
  function fillRevisions() {
    const select = $('sessionRevision'), old = select.value, revs = new Map();
    for (const r of overview) { const k = short(r.revision); if (k === '—') continue; const e = revs.get(k) || {n: 0, id: 0, ms: 0}; e.n++; e.id = Math.max(e.id, r.id); e.ms = Math.max(e.ms, r.started_at_unix_ms); revs.set(k, e); }
    const sorted = [...revs].sort((a, b) => b[1].id - a[1].id); revOrder = sorted.map(([k]) => k);
    select.replaceChildren(el('option', {value: ''}, 'all'), ...sorted.map(([k, e]) => el('option', {value: k}, `${k} · ${e.n} games · ${date(e.ms)}`)));
    select.value = revs.has(old) ? old : '';
  }
  const revColor = rev => { const i = revOrder.indexOf(short(rev)); return i < 0 ? '#8799af' : colors[i % colors.length]; };
  function pooled(rows) {
    const gm = rows.filter(r => r.game), sum = f => gm.reduce((s, r) => s + (f(r) || 0), 0);
    const botMin = sum(r => minutes(r) * (G(r).bots || 0)), shots = sum(r => G(r).shots);
    return {games: gm.length, ms: sum(r => G(r).duration_ms), botMin, kills: sum(r => G(r).kills), deaths: sum(r => G(r).deaths), alone: gm.every(alone), rivalMin: sum(r => minutes(r) * (G(r).rivals || 0)), rivalKills: sum(r => G(r).rival_kills), shots, hits: sum(r => G(r).hits), allShots: sum(r => G(r).all_shots),
      lost: sum(r => G(r).no_end), lostDeath: sum(r => G(r).lost_on_death), evicted: sum(r => G(r).evicted), endCard: sum(r => G(r).end_card), wasted: sum(r => G(r).energy_wasted),
      cap: (() => { const w = gm.filter(r => num(G(r).cap_share)); const m = w.reduce((s, r) => s + minutes(r) * G(r).bots, 0); return m ? w.reduce((s, r) => s + G(r).cap_share * minutes(r) * G(r).bots, 0) / m : null; })()};
  }
  function renderSessions() {
    const rows = shownRows(), p = pooled(rows);
    const truth = rows.filter(r => r.last?.accuracy), mid = a => { const s = a.filter(num).sort((x, y) => x - y); return s.length ? (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2 : null; };
    fillKinds(); const kinds = new Set(rows.filter(r => r.game).map(kindOf));
    $('kindTable').hidden = kinds.size < 2; $('sessionCards').hidden = kinds.size > 1;
    if (kinds.size > 1) renderKinds(rows);
    else fill($('sessionCards'),
      card('Games', String(rows.length), `${clock(p.ms)} played${rows.length - p.games ? ` · ${rows.length - p.games} pending` : ''}`),
      card('Kills / min per bot', fmt(p.botMin ? p.kills / p.botMin : null, 1), `${p.kills} kills in ${fmt(p.botMin, 0)} bot-minutes`, 'good', 'Pooled over the shown games: our kills divided by bot-minutes played.'),
      card('Accuracy', pct(p.shots ? p.hits / p.shots : null), `${p.hits} hits of ${p.shots} launches`, '', 'Opponent hits divided by every deliberate launch (lost shots count as misses).'),
      card('K/D', p.alone ? '—' : fmt(p.deaths ? p.kills / p.deaths : null, 2), `${fmt(p.botMin ? p.deaths / p.botMin : null, 1)} deaths / min per bot`),
      card('Lost shots', pct(p.shots ? p.lost / p.shots : null), `${pct(p.shots ? p.lostDeath / p.shots : null)} shooter died · ${pct(p.shots ? p.evicted / p.shots : null)} evicted · ${pct(p.shots ? p.endCard / p.shots : null)} end card`, p.shots && p.lost / p.shots > .15 ? 'bad' : '', 'Launches that never ended: the energy was spent for nothing.'),
      card('Energy at cap', pct(p.cap), `${fmt(p.wasted, 0)} energy wasted`, p.cap > .02 ? 'bad' : '', 'Share of bot time spent at the 200 energy cap (regeneration thrown away), modelled from the upstream rules.'),
      p.rivalMin ? card('Rival kills / min', fmt(p.rivalKills / p.rivalMin, 1), 'per rival', '', 'Rivals are players that hit with at least a tenth of their shots.') : null,
      truth.length ? card('Missing planets (end)', fmt(mid(truth.map(missing)), 0), `median over ${truth.length} games with a truth map · centre err ${fmt(mid(truth.map(r => r.last.accuracy.median_center_error)), 2)}`) : null,
    );
    renderTrend(rows);
    renderSessionTable(rows);
  }
  function fillKinds() {
    const select = $('sessionGame'), old = select.value, count = new Map(); for (const r of scopedRows()) if (r.game) count.set(kindOf(r), (count.get(kindOf(r)) || 0) + 1);
    if (old && !count.has(old)) count.set(old, 0);
    select.replaceChildren(el('option', {value: ''}, 'every kind'), ...[...count].sort((a, b) => b[1] - a[1]).map(([k, n]) => el('option', {value: k}, `${k} · ${n} game${n === 1 ? '' : 's'}`))); select.value = old;
  }
  // One line per kind of game instead of averages over all of them.
  function renderKinds(rows) {
    const groups = new Map(); for (const r of rows) if (r.game) { const k = kindOf(r); if (!groups.has(k)) groups.set(k, []); groups.get(k).push(r); }
    fill($('kindTable'), el('h3', {}, 'By kind of game', el('span', {className: 'note'}, 'Averages only make sense within one kind. Click a line to show only its games; the filter above lists the rarer kinds too.')),
      table([['kind', 'Our bots, rivals (hit with at least a tenth of their shots) and targets (never fire, or at random); fast energy: more than 3.25 per second'], 'games', 'played', ['kills/min/bot', 'Our kills per minute per bot'], ['rival kills/min', 'Per rival'], ['deaths/min/bot', 'Our deaths per minute per bot'], ['K/D', 'Not shown when only our bots played: each kill is then also our death'], 'accuracy', 'lost'],
        [...groups].sort((a, b) => b[1].length - a[1].length).slice(0, 10).map(([k, list]) => { const p = pooled(list); return {onclick: () => { $('sessionGame').value = k; renderSessions(); }, cells: [k, String(list.length), clock(p.ms), fmt(p.botMin ? p.kills / p.botMin : null, 1), p.rivalMin ? fmt(p.rivalKills / p.rivalMin, 1) : '—', fmt(p.botMin ? p.deaths / p.botMin : null, 1), p.alone ? '—' : fmt(p.deaths ? p.kills / p.deaths : null, 2), pct(p.shots ? p.hits / p.shots : null), pct(p.shots ? p.lost / p.shots : null)]}; })));
  }
  function renderTrend(rows) {
    const [value, f] = TREND[$('trendMetric').value], chrono = rows.filter(r => r.game).sort((a, b) => a.started_at_unix_ms - b.started_at_unix_ms);
    const maxMin = Math.max(1, ...chrono.map(minutes));
    const points = chrono.map((r, i) => [i, value(r), revColor(r.revision), 2 + 4 * Math.sqrt(minutes(r) / maxMin), r]).filter(p => num(p[1]));
    const nearest = x => points.reduce((b, p) => !b || Math.abs(p[0] - x) < Math.abs(b[0] - x) ? p : b, null);
    chart($('trend'), {series: [{label: 'games', dots: true, points}], yMin: 0, yFmt: f, xFmt: v => chrono[Math.round(v)] ? date(chrono[Math.round(v)].started_at_unix_ms) : '', empty: 'no games with statistics yet',
      readout: x => { const p = nearest(x); if (!p) return []; const r = p[4]; return [`Game #${r.id} · ${date(r.started_at_unix_ms)}`, `${$('trendMetric').selectedOptions[0].text}: ${f(p[1])}`, `${kindOf(r)} · ${clock(G(r).duration_ms)} · rev ${short(r.revision)}`, String(r.name || '')]; },
      onClick: x => { const p = nearest(x); if (p) I().open('game', p[4].id); }});
    const revs = [...new Set(chrono.map(r => short(r.revision)))].reverse();
    legend($('trendLegend'), revs.slice(0, 14).map(rv => [rv, revColor(rv)]));
  }
  // Columns: [key, header, help, value(row), render(row, ctx) -> cell content, align]
  const COLS = [
    ['id', '#', 'Capture id', r => r.id],
    ['started', 'started', 'Local start time', r => r.started_at_unix_ms, r => new Date(r.started_at_unix_ms).toLocaleString(undefined, {month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'})],
    ['map', 'map', 'Map index within its client session', r => r.session?.map_index, r => r.session ? String(r.session.map_index) : '—'],
    ['bots', 'players', 'Our bots, rivals (hit with at least a tenth of their shots) and targets (never fire, or at random); fast energy: more than 3.25 per second', kindOf, r => r.game ? el('span', {title: `${(G(r).names || []).join(', ')}${G(r).targets ? ` · ${G(r).targets} targets` : ''}${rivalKpm(r) != null ? ` · ${fmt(rivalKpm(r), 1)} kills/min per rival` : ''}`}, kindOf(r)) : '—'],
    ['length', 'length', 'From the first to the last recorded event', r => G(r).duration_ms, r => clock(G(r).duration_ms)],
    ['kpm', 'kills/min/bot', 'Our kills per minute per bot', kpm, (r, x) => heat(kpm(r), x.kpm, v => fmt(v, 1))],
    ['kills', 'kills', 'Our kills', r => G(r).kills, r => fmt(G(r).kills, 0)],
    ['deaths', 'deaths', 'Our deaths (self-kills included)', r => G(r).deaths, r => fmt(G(r).deaths, 0)],
    ['kd', 'K/D', 'Our kills per death; not shown when only our bots played, since each kill is then also our death', kd, (r, x) => heat(kd(r), x.kd, v => fmt(v, 2))],
    ['acc', 'accuracy', 'Our opponent hits / launches', r => G(r).accuracy, (r, x) => heat(G(r).accuracy, x.acc, pct)],
    ['lost', 'lost', 'Our launches that never ended (hover for the split)', lostShare, (r, x) => G(r).shots ? el('span', {title: `shooter died ${G(r).lost_on_death} · evicted ${G(r).evicted} · end card ${G(r).end_card} of ${G(r).shots} launches`}, heat(lostShare(r), x.lost, pct, true)) : '—'],
    ['cap', 'at cap', 'Share of bot time at the energy cap (modelled)', r => G(r).cap_share, (r, x) => heat(G(r).cap_share, x.cap, pct, true)],
    ['launches', 'launches', 'Deliberate launches of all players', r => G(r).all_shots, r => fmt(G(r).all_shots, 0)],
    ['planets', 'planets', 'Estimated at the last decision · with a truth map: truth planets found', missing, r => !r.last ? '—' : r.last.accuracy ? el('span', {className: r.last.accuracy.missing_planets ? 'neg' : 'pos', title: `${r.last.planets} estimated, ${r.last.accuracy.actual_planets} truth, median centre error ${fmt(r.last.accuracy.median_center_error, 2)}`}, `${r.last.accuracy.actual_planets - r.last.accuracy.missing_planets} of ${r.last.accuracy.actual_planets} found`) : `${r.last.planets ?? '—'} est.`],
    ['rev', 'rev', 'Git revision (click to filter)', r => r.revision, r => r.revision ? el('span', {className: 'linkish', title: `filter to ${short(r.revision)}${r.dirty ? ' (built with uncommitted changes)' : ''}`, onclick: e => { e.stopPropagation(); $('sessionRevision').value = short(r.revision); renderSessions(); }}, el('i', {className: 'dot', style: `background:${revColor(r.revision)}`}), short(r.revision), r.dirty ? '*' : '') : '—'],
    ['open', '', '', () => 0, r => el('span', {className: 'linkish', title: 'Open the map inspector', onclick: e => { e.stopPropagation(); I().open('map', r.id); }}, 'map ›')],
  ];
  // A value tinted by where it sits between the 10th and 90th percentile of its kind of game (green good, red bad).
  function heat(v, range, f, lowIsGood = false) {
    if (!num(v)) return '—'; const span = el('span', {className: 'heat'}, f(v));
    if (range && range[1] > range[0]) { let q = Math.max(0, Math.min(1, (v - range[0]) / (range[1] - range[0]))); if (lowIsGood) q = 1 - q; span.style.background = `rgba(${q < .5 ? '255,90,110' : '90,220,150'},${(Math.abs(q - .5) * .5).toFixed(2)})`; }
    return span;
  }
  function ranges(rows) {
    const r = f => { const v = rows.map(f).filter(num).sort((a, b) => a - b); return v.length > 4 ? [v[Math.floor(v.length * .1)], v[Math.floor(v.length * .9)]] : null; };
    return {kpm: r(kpm), kd: r(kd), acc: r(x => G(x).accuracy), lost: r(lostShare), cap: r(x => G(x).cap_share)};
  }
  // Two-sided 95% t quantiles for 1..30 degrees of freedom; 1.96 beyond.
  const T95 = [12.71, 4.30, 3.18, 2.78, 2.57, 2.45, 2.36, 2.31, 2.26, 2.23, 2.20, 2.18, 2.16, 2.14, 2.13, 2.12, 2.11, 2.10, 2.09, 2.09, 2.08, 2.07, 2.07, 2.06, 2.06, 2.06, 2.05, 2.05, 2.05, 2.04];
  const t95 = df => T95[Math.max(1, Math.floor(df)) - 1] || 1.96;
  // Mean kills/min per bot over games (a game is one sample: its shots are not independent) with its squared standard error.
  function sampled(list, f = kpm) { const v = list.map(f).filter(num), n = v.length, mean = v.reduce((a, x) => a + x, 0) / n; return {n, mean, se2: n > 1 ? v.reduce((a, x) => a + (x - mean) ** 2, 0) / (n - 1) / n : null}; }
  // Welch's interval for the difference of two groups' means; null when either has fewer than 3 games.
  function difference(a, b) { if (a.n < 3 || b.n < 3) return null; const v = a.se2 + b.se2, df = v ? v * v / (a.se2 ** 2 / (a.n - 1) + b.se2 ** 2 / (b.n - 1)) : 1; return {d: a.mean - b.mean, half: t95(df) * Math.sqrt(v)}; }
  function renderSessionTable(rows) {
    const by = $('groupBy').value;
    // Colours compare a game with the others of its kind (at least five), never across kinds.
    const byKind = new Map(); for (const r of scopedRows()) if (r.game) { const k = kindOf(r); if (!byKind.has(k)) byKind.set(k, []); byKind.get(k).push(r); }
    for (const [k, list] of byKind) byKind.set(k, ranges(list));
    const out = [], cellsOf = r => COLS.map(c => el('td', {}, c[4] ? c[4](r, byKind.get(kindOf(r)) || {}) : String(c[3](r) ?? '—')));
    const open = r => () => I().open('game', r.id);
    const title = r => `${r.name || ''}${r.host ? ` · ${r.host}` : ''}${r.ended_by ? ` · ended by ${r.ended_by}` : ''}${r.pending ? ' · statistics pending' : ''}`;
    let node;
    if (by !== 'none') {
      const byRev = by === 'revision', groups = new Map();
      for (const r of rows) { const k = byRev ? `${r.revision}|${kindOf(r)}` : r.session?.id || `capture-${r.id}`; if (byRev && !r.game) continue; if (!groups.has(k)) groups.set(k, []); groups.get(k).push(r); }
      const ordered = [...groups].sort((a, b) => Math.max(...b[1].map(r => r.id)) - Math.max(...a[1].map(r => r.id)));
      ordered.forEach(([k, list], at) => {
        list.sort((a, b) => byRev ? b.id - a.id : (a.session?.map_index ?? 0) - (b.session?.map_index ?? 0));
        const isOpen = byRev ? expanded.has(k) : !collapsed.has(k);
        if (list.length > 1 || byRev) {
          // The group row: its pooled numbers in the same columns as the games.
          const p = pooled(list), kinds = [...new Set(list.filter(r => r.game).map(kindOf))], ctx = kinds.length === 1 && byKind.get(kinds[0]) || {}, names = (list[0].name || '').replaceAll(',', ', ');
          let rate = heat(p.botMin ? p.kills / p.botMin : null, ctx.kpm, v => fmt(v, 1)), last = el('span', {className: 'muted names', title: names}, names);
          if (byRev) {
            const mine = sampled(list), half = mine.n > 1 ? t95(mine.n - 1) * Math.sqrt(mine.se2) : null;
            rate = el('span', {title: half == null ? 'One game: no interval.' : `Mean of ${mine.n} games with its 95% interval.`}, heat(mine.mean, ctx.kpm, v => fmt(v, 1)), el('span', {className: 'muted'}, half == null ? '' : ` ±${fmt(half, 1)}`));
            const prev = ordered.slice(at + 1).find(([, l]) => l[0].revision && kindOf(l[0]) === kindOf(list[0])), diff = prev && difference(mine, sampled(prev[1]));
            const clear = diff && Math.abs(diff.d) > diff.half;
            last = el('span', {className: clear ? diff.d > 0 ? 'pos' : 'neg' : 'muted', title: !prev ? 'No older revision played this kind of game.' : !diff ? 'A comparison needs at least 3 games on both sides.' : `Kills/min per bot against ${short(prev[1][0].revision)}, the previous revision with ${kindOf(list[0])}: ${fmt(diff.d, 1)} ± ${fmt(diff.half, 1)} (95%). Maps were not paired, and rivals may differ in strength.`},
              prev ? el('span', {className: 'linkish', title: 'Compare where the shots of the two revisions went', onclick: e => { e.stopPropagation(); compareRevisions(list, ordered.slice(at + 1).map(o => o[1]).filter(l => l[0].revision && kindOf(l[0]) === kindOf(list[0]))); }}, 'compare › ') : null,
              !prev ? 'first of its kind' : !diff ? 'too few games' : `${diff.d > 0 ? '+' : ''}${fmt(diff.d, 1)} ${clear ? diff.d > 0 ? '▲ better' : '▼ worse' : 'unclear'}`);
          }
          const agg = {id: '', started: el('span', {}, isOpen ? '▾ ' : '▸ ', date(list[0].started_at_unix_ms)), map: `${list.length} ${byRev ? `game${list.length === 1 ? '' : 's'}` : 'maps'}`, bots: el('span', {title: kinds.length > 1 ? kinds.join(' · ') : list[0].name || ''}, kinds.length > 1 ? 'several kinds' : kinds[0] || '—'), length: clock(p.ms),
            kpm: rate, kills: String(p.kills), deaths: String(p.deaths), kd: heat(p.deaths && !p.alone ? p.kills / p.deaths : null, ctx.kd, v => fmt(v, 2)), acc: heat(p.shots ? p.hits / p.shots : null, ctx.acc, pct),
            lost: heat(p.shots ? p.lost / p.shots : null, ctx.lost, pct, true), cap: heat(p.cap, ctx.cap, pct, true), launches: String(p.allShots), planets: last, rev: COLS.find(c => c[0] === 'rev')[4](list[0]), open: ''};
          out.push({className: 'session-head', cells: COLS.map(c => el('td', {}, agg[c[0]] ?? '')), onclick: () => { const set = byRev ? expanded : collapsed; set.has(k) ? set.delete(k) : set.add(k); renderSessionTable(shownRows()); }, title: `${names} · click to ${isOpen ? 'collapse' : 'expand'}`});
          if (!isOpen) return;
        }
        for (const r of list) out.push({cells: cellsOf(r), onclick: open(r), title: title(r), className: list.length > 1 || byRev ? 'in-session' : ''});
      });
      node = table(COLS.map(c => [byRev && c[0] === 'planets' ? 'vs previous' : c[1], byRev && c[0] === 'planets' ? 'Kills/min per bot against the previous revision in the same kind of game; the games below show their map result' : c[2]]), out, {className: 'games'});
    } else {
      const v = COLS[sort.col][3], sorted = [...rows].sort((a, b) => { const x = v(a), y = v(b); if (x == null && y == null) return 0; if (x == null) return 1; if (y == null) return -1; return (x < y ? -1 : x > y ? 1 : 0) * sort.dir; });
      node = table(COLS.map(c => [c[1], c[2]]), sorted.map(r => ({cells: cellsOf(r), onclick: open(r), title: title(r)})), {className: 'games', sort, onSort: i => { sort = {col: i, dir: sort.col === i ? -sort.dir : -1}; renderSessionTable(shownRows()); }});
    }
    node.id = 'sessionTable'; $('sessionTable').replaceWith(node);
  }
  // ---- Two revisions side by side: why did the kill rate change? ----
  const COMPARE_GAMES = 20, summaries = new Map();
  // One game's shares of outcomes and its rates; it reads the whole game, so results are kept.
  function summarize(r) {
    if (!summaries.has(r.id)) summaries.set(r.id, Promise.all([api(`/api/game-stats?id=${r.id}`), api(`/api/postmortem?id=${r.id}`)]).then(([stats, pm]) => {
      const by = new Map(pm.decisions.filter(d => d.begin_sequence != null).map(d => [d.begin_sequence, d])), us = new Set(stats.players.filter(p => p.ours).map(p => p.id)), list = stats.shots.filter(x => us.has(x[S.player]));
      const share = {}; for (const x of list) { const k = window.shots.outcome(x, by.get(x[S.begin])).key; share[k] = (share[k] || 0) + 1 / list.length; }
      return {row: r, truth: stats.truth, share, shots: list.length, rate: minutes(r) && us.size ? list.length / minutes(r) / us.size : null, energy: list.length ? list.reduce((a, x) => a + x[S.v], 0) / list.length : null};
    }).catch(e => { summaries.delete(r.id); throw e; }));
    return summaries.get(r.id);
  }
  let compareToken = 0;
  async function compareRevisions(mine, older, base = older.find(l => l.length >= 3) || older[0]) {
    const box = $('revCompare'), token = ++compareToken, rev = l => short(l[0].revision), newest = l => [...l].sort((a, b) => b.id - a.id).slice(0, COMPARE_GAMES), sides = [newest(mine), newest(base)], total = sides[0].length + sides[1].length;
    const pick = el('select', {title: 'Older revision to compare with', onchange: e => compareRevisions(mine, older, older[e.target.selectedIndex])}, ...older.map(l => el('option', {}, `${rev(l)} · ${l.length} game${l.length === 1 ? '' : 's'}`))); pick.selectedIndex = older.indexOf(base);
    const head = el('h3', {}, `Where the shots went: ${rev(mine)} against `, pick, el('span', {className: 'note'}, `${kindOf(mine[0])}`), el('button', {onclick: () => { compareToken++; box.hidden = true; }}, 'Close')), status = el('div', {className: 'note'}, `Reading ${total} games…`);
    box.hidden = false; fill(box, head, status); box.scrollIntoView({block: 'nearest'});
    // Three games at a time: each is a second or two of server work.
    const queue = sides.flat(), results = new Map(), failed = []; let done = 0;
    await Promise.all([0, 1, 2].map(async () => { while (queue.length && token === compareToken) { const r = queue.shift(); try { results.set(r.id, await summarize(r)); } catch { failed.push(r.id); } if (token === compareToken) status.textContent = `Reading ${total} games… ${++done} done`; } }));
    if (token !== compareToken) return;
    const [a, b] = sides.map(l => l.map(r => results.get(r.id)).filter(g => g?.shots)); if (!a.length || !b.length) { status.textContent = 'No games with shots to compare.'; return; }
    // Without a truth map a miss has no cause, so with any blind game all misses of the map or the timing count as one.
    const blind = [...a, ...b].some(g => !g.truth), merged = new Set(['map_missing', 'map_off', 'map_small', 'early', 'timing', 'miss']);
    const keyOf = k => blind && merged.has(k) ? 'miss' : k, value = key => g => Object.entries(g.share).reduce((t, [k, v]) => t + (keyOf(k) === key ? v : 0), 0);
    const signed = (v, f) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${f(Math.abs(v))}`, pts = v => `${fmt(100 * v, 1)} pts`, share = v => `${fmt(100 * v, 1)}%`;
    const line = (label, f, show, gap, good) => { const x = sampled(a, f), y = sampled(b, f), d = difference(x, y), clear = d && Math.abs(d.d) > d.half; return {title: label.title || '', cells: [label, num(x.mean) ? show(x.mean) : '—', num(y.mean) ? show(y.mean) : '—', signed(x.mean - y.mean, gap), d ? `±${gap(d.half)}` : '—', el('span', {className: clear ? good ? (d.d > 0) === (good > 0) ? 'pos' : 'neg' : '' : 'muted'}, !d ? 'too few games' : clear ? good ? (d.d > 0) === (good > 0) ? '▲ better' : '▼ worse' : 'changed' : 'unclear')]}; };
    const keys = window.shots.OUTCOMES.filter(o => [...a, ...b].some(g => value(o.key)(g) > 0));
    const f1 = v => fmt(v, 1), dot = o => el('span', {title: o.help}, el('i', {className: 'dot', style: `background:${o.color}`}), blind && o.key === 'miss' ? 'missed (any map or timing cause)' : o.label);
    fill(box, head, table(['', rev(mine), rev(base), 'difference', ['95%', 'Half-width of Welch\'s 95% interval; each game is one sample'], ''], [
      line('kills / min per bot', g => kpm(g.row), f1, f1, 1), line('deaths / min per bot', g => dpm(g.row), f1, f1, alone(mine[0]) ? 0 : -1), line('server energy / s', g => G(g.row).energy_rate, f1, f1, 0), ...([...a, ...b].some(g => G(g.row).rivals) ? [line('kills / min per rival', g => rivalKpm(g.row), f1, f1, 0)] : []), line('shots / min per bot', g => g.rate, f1, f1, 0), line('energy per shot', g => g.energy, f1, f1, 0),
      ...keys.map(o => line(dot(o), value(o.key), share, pts, o.key === 'hit' ? 1 : [...(alone(mine[0]) ? ['died', 'target_gone'] : []), 'probe', 'end_card', 'left', 'in_flight', 'other'].includes(o.key) ? 0 : -1))]),
      el('div', {className: 'note'}, `Shares are means over ${a.length} and ${b.length} games${Math.max(mine.length, base.length) > COMPARE_GAMES ? ` (the newest ${COMPARE_GAMES} a side)` : ''}. Maps were not paired, and rivals may differ in strength: check their kill rate. With this many rows about one in twenty looks clear by chance.${blind ? ' Some games had no truth map, so misses are not split by cause.' : ''}${failed.length ? ` ${failed.length} games could not be read.` : ''}`));
  }
  for (const id of ['sessionKind', 'sessionRevision', 'sessionGame', 'hideShort', 'groupBy']) $(id).addEventListener('change', renderSessions);
  $('trendMetric').addEventListener('change', () => renderTrend(shownRows()));

  // ---- One game ----
  let gameToken = 0, game = null, liveWin = Number(localStorage.getItem('liveWindow')) || 30000;
  const REASON_COLORS = {Hit: '#4f9bff', Approach: '#7de3a1', Information: '#e8d96d', low_energy: '#3a4a60', all_hits_doomed: '#8a6d2a', own_hit_pending: '#6a5a8a', no_target: '#5a6a7a', not_recorded: '#2c3a4d'};
  const REASON_LABELS = {Hit: 'shot: predicted hit', Approach: 'shot: approach', Information: 'shot: information', low_energy: 'wait: low energy', all_hits_doomed: 'wait: every hit doomed', own_hit_pending: 'wait: own hit pending', no_target: 'wait: no target', not_recorded: 'wait: reason not recorded'};
  const tFmt = v => clock(v * 1000);

  async function renderGame(id) {
    const token = ++gameToken; game = null; cursor = {t: null, pinned: false};
    $('gameHeader').replaceChildren(el('span', {className: 'note'}, `Loading game #${id}…`));
    for (const n of ['gameCards', 'cursorPanel', 'causeBars', 'phaseBars', 'yieldTable', 'gameMoments', 'decisionBars', 'outcomeBars', 'accuracyPanels', 'killMatrix', 'energyTable', 'shotLog']) $(n).replaceChildren();
    let stats; try { stats = await api(`/api/game-stats?id=${id}`); } catch (e) { $('gameHeader').replaceChildren(el('span', {className: 'note'}, e.message)); return; }
    if (token !== gameToken) return;
    game = {id, stats, decisions: null, pm: null, pmByBegin: new Map()};
    cursor = {t: stats.duration_ms, pinned: false};
    const decisions = api(`/api/decisions?id=${id}`).then(d => { if (token === gameToken) { game.decisions = d.decisions; renderLearning(); renderCards(); renderCursor(); } }).catch(() => {});
    api(`/api/postmortem?id=${id}`).then(d => { if (token !== gameToken) return; game.pm = d.decisions; game.pmByBegin = new Map(d.decisions.filter(r => r.begin_sequence != null).map(r => [r.begin_sequence, r])); decisions.then(() => { renderCauses(); renderPhases(); renderYields(); renderMoments(); renderShotLog(); renderLanes(); }); }).catch(() => { if (token === gameToken) $('causeBars').replaceChildren(el('div', {className: 'note'}, 'Post-mortems unavailable.')); });
    if (!overview.length) await loadSessions().catch(() => {});
    if (token !== gameToken) return;
    laneView = null; renderAll();
    if (!game.pm) $('causeBars').replaceChildren(el('div', {className: 'note'}, 'Working out why each shot missed… (a few seconds for a long game)'));
  }
  function renderAll() { renderHeader(); renderCards(); renderCursor(); renderScoreboard(); renderLanes(); renderKills(); renderAccuracyTime(); renderEnergy(); renderShotsTime(); renderLearning(); renderDecisionMix(); renderOutcomes(); renderAccuracy(); renderMatrix(); renderShotLog(); }
  // A game that is still being recorded: swaps in the newer data; a pinned cursor, the zoom and the selected shot stay.
  async function refreshGame(id) {
    if (!game?.pm || game.id !== id) return false; const token = gameToken;
    const [stats, dec, pm] = await Promise.all([api(`/api/game-stats?id=${id}`), api(`/api/decisions?id=${id}`), api(`/api/postmortem?id=${id}`)]); if (token !== gameToken) return false;
    const chosen = game.selectedShot?.[S.begin];
    game = {id, stats, decisions: dec.decisions, pm: pm.decisions, pmByBegin: new Map(pm.decisions.filter(r => r.begin_sequence != null).map(r => [r.begin_sequence, r]))};
    if (chosen != null) game.selectedShot = stats.shots.find(x => x[S.begin] === chosen);
    if (!cursor.pinned) cursor = {t: stats.duration_ms, pinned: false};
    renderAll(); renderCauses(); renderPhases(); renderYields(); renderMoments(); return true;
  }
  cursorListeners.push(() => { if (game && !$('game').hidden) renderCursorSoon(); });
  let cursorFrame = 0;
  function renderCursorSoon() { if (cursorFrame) return; cursorFrame = requestAnimationFrame(() => { cursorFrame = 0; renderCursor(); }); }
  const name = id => { const p = game.stats.players.find(p => String(p.id) === String(id)); return p?.name ? `${id} ${p.name}` : `player ${id}`; };
  const ours = () => game.stats.players.filter(p => p.ours);
  function decisionAtT(t) { const d = game.decisions; if (!d?.length) return null; const abs = game.stats.started_at_unix_ms + t; let lo = 0, hi = d.length; while (lo < hi) { const m = (lo + hi) >> 1; if (d[m].timestamp_unix_ms <= abs) lo = m + 1; else hi = m; } return d[lo - 1] || null; }
  function renderCursor() {
    if (!game) return; const t = cursor.t ?? game.stats.duration_ms, d = decisionAtT(t), acc = d?.accuracy;
    const extra = d ? [`map ${d.map_planets} planets${acc ? `, ${acc.missing_planets} of ${acc.actual_planets} missing` : ''}`] : [];
    const box = liveTable(game.stats, t, {win: liveWin, onWin: w => { liveWin = w; localStorage.setItem('liveWindow', w); renderCursor(); renderKills(); renderAccuracyTime(); renderEnergy(); }, extra, title: cursor.pinned ? '📌 Game at' : 'Game at'});
    const actions = el('div', {className: 'liveactions'},
      el('span', {className: 'note'}, cursor.pinned ? 'Pinned: click a chart again to release.' : 'Hover any time chart to move the cursor; click to pin it.'),
      el('button', {onclick: () => openMapAt(t)}, `Open map at ${clockT(t)} ›`));
    fill($('cursorPanel'), box, actions);
  }
  // The map inspector at game time t: the last event at or before it.
  function openMapAt(t, extra = {}) { I().open('map', game.id, {t: Math.round(game.stats.started_at_unix_ms + t), ...extra}); }
  function renderHeader() {
    const s = game.stats, m = s.metadata || {}, row = overview.find(r => r.id === game.id), sess = m.session;
    const siblings = sess ? overview.filter(r => r.session?.id === sess.id).sort((a, b) => a.session.map_index - b.session.map_index) : [];
    const at = siblings.findIndex(r => r.id === game.id), prev = siblings[at - 1], next = siblings[at + 1];
    const facts = [m.client_name, sess ? `map ${sess.map_index} of the session of ${date(Number(String(sess.id).split('-')[0]) || s.started_at_unix_ms)}` : null, m.host, `rev ${short(m.build?.git_revision)}${m.build?.source_changes ? ' (dirty)' : ''}`, date(s.started_at_unix_ms), clock(s.duration_ms), m.map?.ended_by ? `ended by ${m.map.ended_by}` : null, s.end_card_ms != null ? `end card at ${clock(s.end_card_ms)}` : null, s.truth ? 'truth map disclosed' : 'blind (no truth map)'].filter(Boolean);
    fill($('gameHeader'), el('b', {}, `Game #${game.id}`), el('span', {}, facts.join(' · ')),
      el('button', {onclick: () => I().open('map', game.id)}, 'Open map inspector ›'),
      prev ? el('button', {onclick: () => I().open('game', prev.id), title: `Game #${prev.id}`}, '‹ previous map') : null,
      next ? el('button', {onclick: () => I().open('game', next.id), title: `Game #${next.id}`}, 'next map ›') : null,
      row?.pending ? el('span', {className: 'note'}, 'statistics still computing') : null);
  }
  function renderCards() {
    if (!game) return;
    const s = game.stats, us = ours(), min = s.duration_ms / 60000, sum = k => us.reduce((t, p) => t + (p[k] || 0), 0);
    const kills = sum('kills'), deaths = sum('deaths'), shots = sum('shots'), hits = sum('hits'), lost = us.reduce((t, p) => t + lostOf(p), 0);
    const lives = us.map(p => p.median_life_ms).filter(num).sort((a, b) => a - b), known = sum('energy_known_ms');
    const capShare = known ? us.reduce((t, p) => t + (p.cap_share || 0) * (p.energy_known_ms || 0), 0) / known : null;
    const others = s.players.filter(p => !p.ours && p.shots > 0), last = game.decisions?.at(-1)?.accuracy;
    fill($('gameCards'),
      card('Kills / min per bot', fmt(us.length && min ? kills / min / us.length : null, 1), `${us.length} bot${us.length === 1 ? '' : 's'} · ${fmt(min ? kills / min : null, 1)} kills/min together`, 'good'),
      card('K / D', `${kills} / ${deaths}`, `K/D ${fmt(deaths ? kills / deaths : null, 2)} · ${sum('debris_kills')} debris kills · ${sum('self_kills')} self-kills`),
      card('Accuracy', pct(shots ? hits / shots : null), `${hits} hits / ${shots} launches · ${pct(sum('finished') ? hits / sum('finished') : null)} of shots that ended`, '', 'Opponent hits by every deliberate launch; the second number leaves out launches without an end.'),
      card('Lost shots', pct(shots ? lost / shots : null), `${sum('lost_on_death')} shooter died · ${sum('evicted')} evicted · ${sum('end_card')} end card`, shots && lost / shots > .15 ? 'bad' : '', 'Launches that never ended: their energy bought nothing.'),
      card('Energy', fmt(sum('energy_spent') / Math.max(1, us.length), 0), `spent per bot · mean ${fmt(us.reduce((t, p) => t + (p.energy_mean || 0) * (p.energy_known_ms || 0), 0) / Math.max(1, known), 0)} · at launch ${fmt(us.reduce((t, p) => t + (p.energy_at_launch || 0), 0) / Math.max(1, us.length), 0)} · ${pct(capShare)} at cap`, capShare > .02 ? 'bad' : '', `Modelled from the upstream rules (regeneration ${fmt(s.energy.rate, 2)}/s, ${s.energy.rate_source}), exact at every report of our own energy.`),
      card('Median life', secs(lives[(lives.length - 1) >> 1]), 'completed lives only'),
      others.length ? card('Opponents', String(others.length), `${others.reduce((t, p) => t + p.kills, 0)} kills · best ${fmt(Math.max(...others.map(p => p.kills_per_min)), 1)}/min`) : null,
      last ? card('Map at the end', `${last.missing_planets} missing`, `${last.matched_planets} of ${last.actual_planets} matched · centre err ${fmt(last.median_center_error, 2)}`, last.missing_planets ? 'bad' : 'good') : null,
    );
  }
  let boardSort = {col: 1, dir: -1};
  function renderScoreboard() {
    const cols = [['player'], ['kills'], ['deaths'], ['K/D'], ['k/min'], ['launches'], ['hits'], ['accuracy', 'Opponent hits / launches'], ['planet'], ['escaped'], ['lost', 'Launches that never ended (hover for the split)'], ['self-kills'], ['debris kills'], ['median life'], ['first kill'], ['best streak'], ['energy spent'], ['mean v', 'Mean launch velocity (= energy per shot)'], ['dist / shot', 'Flight distance per shot that ended']];
    const val = [p => p.id, p => p.kills, p => p.deaths, p => p.deaths ? p.kills / p.deaths : null, p => p.kills_per_min, p => p.shots, p => p.hits, p => p.accuracy, p => p.planet, p => p.escaped, lostOf, p => p.self_kills, p => p.debris_kills, p => p.median_life_ms, p => p.first_kill_ms, p => p.best_streak, p => p.energy_spent, p => p.mean_velocity, p => p.finished && p.distance != null ? p.distance / p.finished : null];
    const players = [...game.stats.players].filter(p => p.shots || p.kills || p.deaths).sort((a, b) => { const x = val[boardSort.col](a), y = val[boardSort.col](b); return ((x ?? -1) < (y ?? -1) ? -1 : (x ?? -1) > (y ?? -1) ? 1 : 0) * boardSort.dir; });
    const swatch = p => el('span', {}, el('i', {className: 'dot', style: `background:${playerColor(p.id)}`}), name(p.id));
    const node = table(cols.map(c => c.length > 1 ? c : c[0]), players.map(p => ({className: p.ours ? 'ours' : '', cells: [swatch(p), p.kills, p.deaths, fmt(p.deaths ? p.kills / p.deaths : null, 2), fmt(p.kills_per_min, 1), p.shots, p.hits, pct(p.accuracy), p.planet, p.escaped, el('td', {title: lostTitle(p)}, String(lostOf(p))), p.self_kills, p.debris_kills, secs(p.median_life_ms), secs(p.first_kill_ms), p.best_streak, fmt(p.energy_spent, 0), fmt(p.mean_velocity, 1), fmt(val[18](p), 0)]})), {sort: boardSort, onSort: i => { boardSort = {col: i, dir: boardSort.col === i ? -boardSort.dir : -1}; renderScoreboard(); }});
    node.id = 'scoreboard'; $('scoreboard').replaceWith(node);
  }

  // ---- Every shot: one lane per shooting player, each launch a bar from launch to end coloured by its fate ----
  let laneView = null, laneHits = [], laneDrag = null;
  function laneData() {
    const s = game.stats, shooters = s.players.filter(p => p.shots > 0).sort((a, b) => b.ours - a.ours || a.id - b.id), byPlayer = new Map(shooters.map(p => [p.id, []]));
    for (const shot of s.shots || []) byPlayer.get(shot[S.player])?.push(shot);
    return shooters.map(p => { const list = byPlayer.get(p.id), packed = packRows(list, p.ours ? 8 : 4); return {p, list, rows: packed.rows, count: packed.count}; });
  }
  function renderLanes() {
    const cv = $('laneChart'); if (!game) return;
    game.lanes = laneData();
    const used = new Set(game.stats.shots.map(x => window.shots.outcome(x, game.pmByBegin.get(x[S.begin])).key));
    legend($('laneLegend'), window.shots.OUTCOMES.filter(o => used.has(o.key)).map(o => [o.label, o.color, false, o.help]));
    if (!cv._wired) {
      cv._wired = true;
      cv.addEventListener('wheel', e => { if (!game) return; e.preventDefault(); const g = cv._geom; if (!g) return; const r = cv.getBoundingClientRect(), t = g.invT(e.clientX - r.left), [a, b] = laneView || [0, game.stats.duration_ms], f = Math.exp(e.deltaY * .0015), span = Math.max(2000, Math.min(game.stats.duration_ms, (b - a) * f)); let a2 = t - (t - a) * span / (b - a); a2 = Math.max(0, Math.min(game.stats.duration_ms - span, a2)); laneView = span >= game.stats.duration_ms ? null : [a2, a2 + span]; drawLanes(); }, {passive: false});
      cv.addEventListener('pointerdown', e => { const g = cv._geom; if (!g || !laneView) return; if (e.shiftKey || e.button === 1) { laneDrag = {x: e.clientX, view: [...laneView], g}; cv.setPointerCapture(e.pointerId); } });
      cv.addEventListener('pointermove', e => {
        const g = cv._geom; if (!g) return; const r = cv.getBoundingClientRect(), px = e.clientX - r.left, py = e.clientY - r.top;
        if (laneDrag) { const dt = (e.clientX - laneDrag.x) / (g.w - g.L - g.R) * (laneDrag.view[1] - laneDrag.view[0]), span = laneDrag.view[1] - laneDrag.view[0]; let a = Math.max(0, Math.min(game.stats.duration_ms - span, laneDrag.view[0] - dt)); laneView = [a, a + span]; drawLanes(); return; }
        if (!cursor.pinned) setCursor(g.invT(px), false);
        const hit = laneHit(px, py); if (hit) showTip(e, shotLines(hit)); else hideTip();
        cv.style.cursor = hit ? 'pointer' : 'crosshair';
      });
      cv.addEventListener('pointerup', () => { laneDrag = null; });
      cv.addEventListener('mouseleave', hideTip);
      cv.addEventListener('dblclick', () => { laneView = null; drawLanes(); });
      cv.addEventListener('click', e => { if (laneDrag) return; const g = cv._geom; if (!g) return; const r = cv.getBoundingClientRect(), hit = laneHit(e.clientX - r.left, e.clientY - r.top); if (hit) { selectShot(hit); return; } setCursor(g.invT(e.clientX - r.left), !cursor.pinned); });
    }
    drawLanes();
  }
  function laneHit(px, py) { let best = null; for (const h of laneHits) if (px >= h.x0 - 2 && px <= h.x1 + 2 && py >= h.y - 3 && py <= h.y + 3) { const d = Math.abs(py - h.y); if (!best || d < best.d) best = {...h, d}; } return best?.shot || null; }
  function shotLines(shot) {
    const pm = game.pmByBegin.get(shot[S.begin]), flight = shot[S.end] != null ? shot[S.end] - shot[S.launch] : null;
    return [`${name(shot[S.player])} · ${clockT(shot[S.launch])} · v${fmt(shot[S.v], 0)} at ${fmt(shot[S.angle], 1)}°`, `${window.shots.outcome(shot, pm).label}${shot[S.victim] != null ? ` → ${name(shot[S.victim])}` : ''}`, `${shot[S.fate] < ENDED ? 'flight' : 'gone after'} ${secs(flight)}${shot[S.samples] ? ` · ${shot[S.samples]} samples` : ''}${shot[S.energy] != null ? ` · energy before ${fmt(shot[S.energy], 0)}` : ''}`, ...(pm ? [`decision #${pm.sequence}: ${I().causeText(pm)}`] : []), 'click: details and a link to the map'];
  }
  const laneColor = x => window.shots.outcome(x, game.pmByBegin.get(x[S.begin])).color;
  function drawLanes() {
    const cv = $('laneChart'); if (!cv || !game?.lanes || !cv.offsetParent) return;
    const lanes = game.lanes, ROW = 4, GAP = 8, L = 110, R = 10, T = 17, B = 20, dpr = devicePixelRatio || 1, w = cv.getBoundingClientRect().width || 800;
    const h = T + B + lanes.reduce((s, l) => s + l.count * ROW + GAP + 6, 0);
    cv.style.height = `${h}px`; cv.width = Math.round(w * dpr); cv.height = Math.round(h * dpr);
    const c = cv.getContext('2d'); c.setTransform(dpr, 0, 0, dpr, 0, 0); c.font = '10px ui-monospace,monospace';
    const [a, b] = laneView || [0, game.stats.duration_ms], X = t => L + (t - a) / (b - a) * (w - L - R);
    cv._geom = {L, R, w, invT: px => a + (px - L) / (w - L - R) * (b - a)};
    laneHits = [];
    const deaths = new Map(); for (const k of game.stats.kills) { if (!deaths.has(k[2])) deaths.set(k[2], []); deaths.get(k[2]).push(k); }
    let y = T;
    for (const lane of lanes) {
      const height = lane.count * ROW + 6;
      c.fillStyle = lane.p.ours ? '#111c2b' : '#0d1520'; c.fillRect(L, y, w - L - R, height);
      c.fillStyle = playerColor(lane.p.id); c.fillRect(L - 4, y, 3, height);
      c.fillStyle = lane.p.ours ? '#e7edf6' : '#8799af'; c.textAlign = 'right'; c.fillText(name(lane.p.id).slice(0, 15), L - 8, y + height / 2 + 3); c.textAlign = 'left';
      lane.list.forEach((s, i) => {
        const t0 = s[S.launch], t1 = s[S.end] ?? t0; if (t1 < a || t0 > b) return;
        const x0 = X(t0), x1 = Math.max(x0 + 1.5, X(t1)), yy = y + 3 + lane.rows[i] * ROW + 1, fate = s[S.fate];
        c.fillStyle = laneColor(s); c.globalAlpha = fate < ENDED ? .95 : .75; c.fillRect(x0, yy - 1.5, x1 - x0, 3); c.globalAlpha = 1;
        if (fate >= ENDED) { c.fillStyle = laneColor(s); c.fillRect(x1 - 1, yy - 2, 2, 4); }
        laneHits.push({x0, x1, y: yy, shot: s});
      });
      // Deaths of this player: red notches under its lane; kills it made: green above.
      for (const k of deaths.get(lane.p.id) || []) { if (k[0] < a || k[0] > b) continue; const x = X(k[0]); c.fillStyle = k[1] === k[2] ? '#ff9dcf' : '#ff4d6a'; c.fillRect(x - .75, y + height, 1.5, 4); }
      for (const k of game.stats.kills) { if (k[1] !== lane.p.id || k[1] === k[2] || k[0] < a || k[0] > b) continue; const x = X(k[0]); c.fillStyle = '#7de3a1'; c.fillRect(x - .75, y - 3, 1.5, 3); }
      y += height + GAP;
    }
    if (game.stats.end_card_ms != null && game.stats.end_card_ms >= a && game.stats.end_card_ms <= b) { const x = X(game.stats.end_card_ms); c.fillStyle = '#ffffff10'; c.fillRect(x, T, w - R - x, h - T - B); c.fillStyle = '#8799af'; c.fillText('end card', Math.min(x + 3, w - R - c.measureText('end card').width - 2), 10); }
    c.fillStyle = '#7d8ea5'; c.textAlign = 'center';
    for (let k = 0; k <= 8; k++) { const t = a + (b - a) * k / 8; c.fillText(clock(t), Math.max(L + 14, Math.min(w - R - 14, X(t))), h - 6); }
    c.textAlign = 'left';
    if (cursor.t != null && cursor.t >= a && cursor.t <= b) { const x = X(cursor.t); c.strokeStyle = cursor.pinned ? '#ffe27a' : '#ffe27a77'; c.lineWidth = cursor.pinned ? 1.5 : 1; c.beginPath(); c.moveTo(x, T); c.lineTo(x, h - B); c.stroke(); }
    if (game.selectedShot) { const hit = laneHits.find(h => h.shot === game.selectedShot); if (hit) { c.strokeStyle = '#ffe27a'; c.lineWidth = 1.5; c.strokeRect(hit.x0 - 2, hit.y - 3, hit.x1 - hit.x0 + 4, 6); } }
    $('laneZoom').textContent = laneView ? `showing ${clock(a)}–${clock(b)} · double-click to reset` : 'scroll to zoom, Shift+drag to pan';
  }
  function selectShot(shot) {
    game.selectedShot = shot; setCursor(shot[S.launch], true);
    const pm = game.pmByBegin.get(shot[S.begin]);
    const box = el('div', {className: 'shotcard'}, ...shotLines(shot).slice(0, -1).map((t, i) => el(i ? 'div' : 'b', {}, t)),
      el('div', {}, pm ? el('button', {onclick: () => I().open('map', game.id, {seq: String(pm.sequence), bot: name(shot[S.player]).split(' ')[1]})}, `Open decision #${pm.sequence} ›`) : null,
        el('button', {onclick: () => I().open('map', game.id, {seq: `event:${shot[S.fin] ?? shot[S.begin]}`})}, shot[S.fin] != null ? 'Show the path on the map ›' : 'Show the launch on the map ›')));
    fill($('laneSelection'), box);
    drawLanes();
  }

  // ---- Time charts ----
  function rollingRate(times, dur, win, step) { const out = []; let lo = 0, hi = 0; for (let t = 0; t <= dur; t += step) { while (hi < times.length && times[hi] <= t) hi++; while (lo < hi && times[lo] <= t - win) lo++; out.push([t / 1000, t < win * .5 ? NaN : (hi - lo) * 60000 / Math.min(win, Math.max(t, 1))]); } return out; }
  function renderKills() {
    const s = game.stats, dur = s.duration_ms, mode = $('killMode').value, players = s.players.filter(p => p.ours || p.shots > 0);
    const series = players.map(p => {
      const times = s.kills.filter(k => k[1] === p.id && k[2] !== p.id).map(k => k[0]);
      const points = mode === 'rate' ? rollingRate(times, dur, liveWin, Math.max(500, dur / 400)) : [[0, 0], ...times.map((t, i) => [t / 1000, i + 1]), [dur / 1000, times.length]];
      return {label: name(p.id), color: playerColor(p.id), points, step: mode !== 'rate', width: p.ours ? 2 : 1.2, dash: p.ours ? [] : [4, 3]};
    });
    chart($('killChart'), {series, time: true, xMin: 0, xMax: dur / 1000, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, mode === 'rate' ? 1 : 0)});
    legend($('killLegend'), players.map(p => [`${name(p.id)} ${p.kills}`, playerColor(p.id), !p.ours]));
  }
  // Rolling accuracy: hits / shots resolved within the trailing window (our bots each, opponents pooled), and launches
  // per minute on the same window.
  function renderAccuracyTime() {
    const s = game.stats, dur = s.duration_ms, win = liveWin, step = Math.max(500, dur / 300), mode = $('accMode').value;
    const groups = [...ours().map(p => [name(p.id), new Set([p.id]), playerColor(p.id), false]), ...(s.players.some(p => !p.ours && p.shots) ? [['opponents', new Set(s.players.filter(p => !p.ours).map(p => p.id)), '#8799af', true]] : [])];
    const series = groups.map(([label, ids, color, dash]) => {
      const list = (s.shots || []).filter(x => ids.has(x[S.player]));
      if (mode === 'rate') return {label, color, dash: dash ? [4, 3] : [], points: rollingRate(list.map(x => x[S.launch]), dur, win, step)};
      const ev = list.filter(x => x[S.end] != null).map(x => [x[S.end], x[S.fate] === 0 ? 1 : 0]).sort((a, b) => a[0] - b[0]), points = []; let lo = 0, hi = 0, hits = 0;
      for (let t = 0; t <= dur; t += step) { while (hi < ev.length && ev[hi][0] <= t) hits += ev[hi++][1]; while (lo < hi && ev[lo][0] <= t - win) hits -= ev[lo++][1]; const n = hi - lo; points.push([t / 1000, n >= 4 ? hits / n : NaN]); }
      return {label, color, dash: dash ? [4, 3] : [], points};
    });
    const team = ours(), finalAcc = team.reduce((t, p) => t + p.hits, 0) / Math.max(1, team.reduce((t, p) => t + p.shots, 0));
    chart($('accChart'), mode === 'rate' ? {series, time: true, xMin: 0, xMax: dur / 1000, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, 0)} : {series, time: true, xMin: 0, xMax: dur / 1000, yMin: 0, yMax: 1, xFmt: tFmt, yFmt: pct, hlines: [{y: finalAcc, label: `our game accuracy ${pct(finalAcc)}`, color: '#7de3a1'}]});
    legend($('accLegend'), groups.map(([label, , color, dash]) => [label, color, dash]));
  }
  function renderEnergy() {
    const mean = $('energyMode').value === 'mean', s = game.stats, e = s.energy, series = Object.entries(e.series || {}).filter(([id]) => s.players.find(p => String(p.id) === id)?.ours).map(([id, values]) => { const p = s.players.find(p => String(p.id) === id); return {label: name(id), color: playerColor(id), dash: p?.ours ? [] : [4, 3], width: p?.ours ? 1.6 : 1, alpha: p?.ours ? 1 : .6, points: mean ? window.shots.rollingEnergy(e, [id], s.duration_ms, liveWin, Math.max(500, s.duration_ms / 300)).map(([t, v]) => [t / 1000, v ?? NaN]) : values.map((v, i) => [i * e.step_ms / 1000, v ?? NaN])}; }).filter(x => x.points.some(p => Number.isFinite(p[1])));
    const peak = Math.max(0, ...series.flatMap(x => x.points.map(p => p[1])).filter(Number.isFinite));
    chart($('energyChart'), {series, time: true, xMin: 0, xMax: s.duration_ms / 1000, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, 0), hlines: peak > 120 ? [{y: e.cap, label: 'cap', color: '#ff4d6a'}] : [], empty: 'no energy known'});
    legend($('energyLegend'), [...series.map(x => [x.label, x.color, x.dash.length > 0]), ['', 'transparent', false, '']].slice(0, -1));
    const rows = s.players.filter(p => p.shots > 0).sort((a, b) => b.ours - a.ours || a.id - b.id).map(p => ({className: p.ours ? 'ours' : '', cells: [el('span', {}, el('i', {className: 'dot', style: `background:${playerColor(p.id)}`}), name(p.id)), fmt(p.energy_spent, 0), fmt(p.energy_earned, 0), el('td', {title: lostTitle(p)}, fmt(p.shots ? lostOf(p) / p.shots * p.energy_spent : null, 0)), fmt(p.energy_wasted, 0), pct(p.cap_share), fmt(p.energy_mean, 0), fmt(p.energy_at_launch, 0), fmt(p.mean_velocity, 1), fmt(p.energy_spent && p.kills ? p.energy_spent / p.kills : null, 0)]}));
    fill($('energyTable'), table(['player', ['spent', 'Launch velocities summed (a shot costs its velocity)'], ['earned', 'Half the victim\'s energy on every kill'], ['spent on lost', 'Estimated: lost launches × mean velocity'], ['wasted', 'Regeneration thrown away at the cap'], ['at cap', 'Share of known time at the cap'], ['mean', 'Mean energy over known time'], ['at launch', 'Mean energy just before a launch'], ['mean v', 'Mean launch velocity'], ['per kill', 'Energy spent per kill']], rows),
      el('div', {className: 'note'}, `Modelled from the upstream rules: spawn 20, a shot costs its velocity, a killer gains half its victim's energy, regeneration ${fmt(e.rate, 2)}/s (${e.rate_source === 'measured' ? 'measured from our reports' : 'default'}) clamped at ${e.cap}; reset to the exact value at each of our energy reports. Other players' energy is unknown until they first spawn.`));
  }
  // Launches per time bin by fate (our bots; the bot selector of the lanes does not apply).
  function renderShotsTime() {
    const s = game.stats, dur = s.duration_ms, who = $('shotsWho').value, ids = new Set(s.players.filter(p => who === 'ours' ? p.ours : !p.ours).map(p => p.id));
    const bin = Math.max(5000, Math.ceil(dur / 60 / 5000) * 5000), stacks = [];
    for (let t = 0; t < dur; t += bin) stacks.push({x0: t / 1000, x1: Math.min(dur, t + bin) / 1000, parts: FATES.map(([, label, color]) => [0, color, label])});
    for (const x of s.shots || []) { if (!ids.has(x[S.player])) continue; const b = stacks[Math.min(stacks.length - 1, Math.floor(x[S.launch] / bin))]; if (b) b.parts[x[S.fate]][0]++; }
    chart($('shotsChart'), {stacks, time: true, xMin: 0, xMax: dur / 1000, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, 0), empty: 'no launches'});
    const used = new Set((s.shots || []).filter(x => ids.has(x[S.player])).map(x => x[S.fate]));
    legend($('shotsLegend'), FATES.filter((f, i) => used.has(i)).map(([, label, color, help]) => [label, color, false, help]));
    $('shotsBin').textContent = `${bin / 1000} s bins by launch time`;
  }
  function renderLearning() {
    const d = game?.decisions; if (!d) { chart($('learnChart'), {series: [], empty: 'loading decisions…'}); return; }
    const t0 = game.stats.started_at_unix_ms, x = r => (r.timestamp_unix_ms - t0) / 1000, truth = d.find(r => r.accuracy)?.accuracy?.actual_planets;
    const series = [{label: 'estimated planets', color: '#ffc45b', points: d.map(r => [x(r), r.map_planets]), step: true}];
    if (truth) series.push({label: 'missing truth planets', color: '#ff4d6a', points: d.filter(r => r.accuracy).map(r => [x(r), r.accuracy.missing_planets]), step: true});
    const lagged = d.filter(r => r.lag?.paths >= 2).length;
    chart($('learnChart'), {series, time: true, xMin: 0, xMax: game.stats.duration_ms / 1000, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, 0), hlines: truth ? [{y: truth, label: `${truth} truth planets`, color: '#60dcff'}] : []});
    legend($('learnLegend'), [['estimated planets', '#ffc45b'], ...(truth ? [['missing truth planets', '#ff4d6a'], ['truth count', '#60dcff', true]] : []), [`${lagged} of ${d.length} decisions read a belief ≥ 2 paths behind`, '#ff5cc8']]);
  }
  // One row per outcome, one column per bot: what each bot's shots came to, and the energy spent on them.
  function renderCauses() {
    const box = $('causeBars'); if (!game?.pm) return;
    const us = ours(), S2 = window.shots, pmOf = x => game.pmByBegin.get(x[S.begin]), mine = game.stats.shots.filter(x => us.some(p => p.id === x[S.player]));
    const groups = S2.breakdown(mine, pmOf, game.stats), total = mine.length, spent = mine.reduce((a, x) => a + x[S.v], 0);
    const watch = (key, list, bot) => () => { const first = list[0], pm = first && pmOf(first); if (first) I().open('map', game.id, {jump: `out:${key}`, bot: bot?.name || 'all', seq: String(pm ? pm.sequence : `event:${first[S.begin]}`)}); };
    const rows = groups.flatMap(g => [g, ...g.split.map(x => ({...x, sub: true}))]).map(g => ({title: `${g.help}${g.own ? ` ${g.own} of these kills were by our own bots.` : ''} Click to watch.`, onclick: watch(g.key, g.shots), cells: [
      g.sub ? el('span', {className: 'muted', style: 'padding-left:20px'}, g.label) : el('span', {}, el('i', {className: 'dot', style: `background:${g.color}`}), g.label), el('td', {className: 'bar'}, el('div', {className: 'hbar'}, el('i', {style: `width:${100 * g.shots.length / total}%;background:${g.color}`}))), pct(g.shots.length / total), String(g.shots.length), pct(g.energy / spent),
      ...us.map(p => { const list = g.shots.filter(x => x[S.player] === p.id), all = mine.filter(x => x[S.player] === p.id).length; return el('td', {className: 'linkish', title: `${list.length} of ${all} shots of ${p.name || p.id}`, onclick: e => { e.stopPropagation(); watch(g.key, list, p)(); }}, list.length ? pct(list.length / all) : '·'); })]}));
    fill(box, total ? table(['outcome', '', 'share', 'shots', ['energy', 'Share of the energy our bots spent on shots'], ...us.map(p => p.name || `player ${p.id}`)], rows, {className: 'fates'}) : el('div', {className: 'note'}, 'Our bots fired no shots.'));
  }
  // Time per phase between shots, one bar per bot.
  function renderPhases() {
    const P = window.shots.PHASES, used = new Set(), rows = ours().map(p => {
      const sum = {}; let total = 0; for (const [a, b, k] of window.shots.phases(game.stats, game.pm, p.id)) { sum[k] = (sum[k] || 0) + b - a; total += b - a; used.add(k); }
      if (!total) return null; const list = game.stats.shots.filter(x => x[S.player] === p.id).length;
      return el('div', {style: 'margin:6px 0'}, el('div', {className: 'note', style: 'margin:0 0 2px'}, `${name(p.id)} · a shot every ${fmt(total / 1000 / Math.max(1, list), 1)} s`),
        hbar(Object.keys(P).map(k => [k, Math.round((sum[k] || 0) / 100) / 10, P[k][1], `${P[k][0]}, seconds`]), total / 1000));
    }).filter(Boolean);
    const leg = el('div', {className: 'stack-legend'}); legend(leg, Object.keys(P).filter(k => used.has(k)).map(k => [P[k][0], P[k][1], false, P[k][2]]));
    fill($('phaseBars'), ...(rows.length ? rows : [el('div', {className: 'note'}, 'This recording has no decision times.')]), leg);
  }
  function renderYields() {
    const pmOf = x => game.pmByBegin.get(x[S.begin]), us = new Set(ours().map(p => p.id)), list = game.stats.shots.filter(x => us.has(x[S.player])), rows = window.shots.yields(list, pmOf);
    const doomed = list.filter(x => x[S.fate] < 7 && pmOf(x)?.victim != null && pmOf(x).own_doom != null), hit = l => l.length ? pct(l.filter(x => x[S.fate] === 0).length / l.length) : '—', [risky, safe] = [true, false].map(v => doomed.filter(x => (pmOf(x).own_doom >= .25) === v));
    fill($('yieldTable'), rows.length ? table([['planned flight', 'Flight time to the target the decision predicted'], 'shots', 'hit', ['we died', 'Lost to our deaths: the shooter died, usually twice, before the shot arrived'], ['target dead', 'The target had been killed before the shot arrived'], ['hits/100 E', 'Hits per 100 energy spent on these shots']], rows.map(r => ({cells: [r.hi === Infinity ? `over ${fmt(r.lo / 60, 1)} s` : `${fmt(r.lo / 60, 1)}–${fmt(r.hi / 60, 1)} s`, r.shots, pct(r.hit / r.shots), pct(r.died / r.shots), pct(r.target_gone / r.shots), fmt(100 * r.hit / r.energy, 1)]}))) : el('div', {className: 'note'}, 'No aimed shots on record.'),
      risky.length ? el('div', {className: 'note'}, `Fired while the bot expected to die within 1.5 s (chance 25% or more): ${risky.length} shots, ${hit(risky)} hit. Otherwise: ${safe.length} shots, ${hit(safe)} hit.`) : null);
  }
  function renderMoments() {
    const list = window.shots.moments(game.stats, ours().map(p => p.id), x => game.pmByBegin.get(x[S.begin]), id => game.stats.players.find(p => p.id === id)?.name || `player ${id}`);
    fill($('gameMoments'), window.shots.momentList(list, clockT, m => openMapAt(m.t, {tab: 'watch'})));
  }
  function renderDecisionMix() {
    const mix = game.stats.decisions, keys = new Set(), rows = [];
    for (const [b, m] of Object.entries(mix)) {
      const segs = [...Object.entries(m.shots), ...Object.entries(m.waits)].map(([k, n]) => { keys.add(k); return [k, n, REASON_COLORS[k] || '#8799af', REASON_LABELS[k] || k]; });
      const shots = Object.values(m.shots).reduce((a, c) => a + c, 0);
      rows.push(el('div', {style: 'margin:6px 0'}, el('div', {className: 'note', style: 'margin:0 0 2px'}, `${b} · ${m.total} decisions · ${shots} shots (${pct(shots / m.total)})`), hbar(segs, m.total)));
    }
    const leg = el('div', {className: 'stack-legend'}); legend(leg, [...keys].map(k => [REASON_LABELS[k] || k, REASON_COLORS[k] || '#8799af']));
    $('decisionBars').replaceChildren(...(rows.length ? rows : [el('div', {className: 'note'}, 'No targeting decisions recorded.')]), leg);
  }
  function renderOutcomes() {
    const players = game.stats.players.filter(p => p.shots > 0), rows = [];
    for (const p of players.sort((a, b) => b.ours - a.ours || a.id - b.id)) rows.push(el('div', {style: 'margin:6px 0'}, el('div', {className: 'note', style: 'margin:0 0 2px'}, `${name(p.id)} · ${p.shots} launches · ${pct(p.accuracy)} hit · ${pct(p.shots ? lostOf(p) / p.shots : null)} lost`), hbar(FATES.map(([k, label, color]) => [k, p[k], color, label]), p.shots)));
    const used = FATES.filter(([k]) => players.some(p => p[k]));
    const leg = el('div', {className: 'stack-legend'}); legend(leg, used.map(([, label, color, help]) => [label, color, false, help]));
    $('outcomeBars').replaceChildren(...rows, leg, el('div', {className: 'note'}, 'Hover a legend entry for what it means. Shots without an end are inferred from upstream\'s 16-slot shot ring: every launch (debris too) takes the slot of the 16th-latest one.'));
  }
  function renderAccuracy() {
    const s = game.stats, us = ours(), others = s.players.filter(p => !p.ours && p.shots > 0);
    const groups = [...us.map(p => [name(p.id), [p], playerColor(p.id)]), ...(others.length ? [['opponents', others, '#8799af']] : [])];
    const panels = [['quarters', ['Q1', 'Q2', 'Q3', 'Q4'], 'Accuracy by quarter (launch time; lost launches count as misses)'], ['by_speed', ['< 10', '10–20', '≥ 20'], 'Accuracy by launch speed'], ['by_flight', ['< 100', '100–300', '≥ 300'], 'Accuracy by flight length (samples ≈ ticks, ended shots)'], ['by_distance', ['< 500', '500–1500', '≥ 1500'], 'Accuracy by flight distance (world units, ended shots)']];
    $('accuracyPanels').replaceChildren(...panels.map(([key, labels, title]) => {
      const rows = labels.map((label, i) => ({cells: [label, ...groups.map(([, list, color]) => { const shots = list.reduce((t, p) => t + (p[key]?.[i]?.shots || 0), 0), hits = list.reduce((t, p) => t + (p[key]?.[i]?.hits || 0), 0); const td = el('td', {title: `${hits} hits of ${shots}`}, shots ? `${pct(hits / shots)} · ${shots}` : '—'); if (shots) td.style.background = `linear-gradient(90deg, ${color}33 ${100 * hits / shots}%, transparent 0)`; return td; })]}));
      return el('div', {className: 'panel'}, el('h3', {}, title), el('div', {style: 'overflow-x:auto'}, table(['', ...groups.map(g => g[0])], rows)));
    }));
  }
  function renderMatrix() {
    const s = game.stats, ids = s.players.filter(p => p.kills || p.deaths).map(p => p.id), count = new Map();
    for (const k of s.kills) { const key = `${k[1]}:${k[2]}`; count.set(key, (count.get(key) || 0) + 1); }
    const max = Math.max(1, ...count.values());
    const rows = ids.map(a => ({cells: [name(a), ...ids.map(b => { const n = count.get(`${a}:${b}`) || 0, td = el('td', {title: `${name(a)} killed ${name(b)} ${n}×`}, n ? String(n) : '·'); if (n) td.style.background = `rgba(${a === b ? '255,157,207' : '255,77,106'},${.15 + .6 * n / max})`; return td; })]}));
    $('killMatrix').replaceChildren(ids.length ? table(['killer ↓ / victim →', ...ids.map(name)], rows, {className: 'matrix'}) : el('div', {className: 'note'}, 'No kills recorded.'));
  }
  // ---- Shot log: every launch of the chosen players with its fate, flight, energy and post-mortem cause ----
  let logLimit = 200;
  function renderShotLog() {
    if (!game) return; const box = $('shotLog'), s = game.stats;
    const whoSel = $('logWho'), fateSel = $('logFate');
    if (!whoSel.options.length || whoSel.dataset.game !== String(game.id)) { whoSel.dataset.game = String(game.id); whoSel.replaceChildren(el('option', {value: 'ours'}, 'our bots'), el('option', {value: 'all'}, 'everyone'), ...s.players.filter(p => p.shots > 0).map(p => el('option', {value: String(p.id)}, name(p.id)))); }
    const who = whoSel.value, f = fateSel.value;
    const keep = x => (who === 'all' || (who === 'ours' ? s.players.find(p => p.id === x[S.player])?.ours : String(x[S.player]) === who))
      && (f === 'all' || (f === 'hits' ? x[S.fate] === 0 : f === 'misses' ? x[S.fate] > 0 && x[S.fate] < ENDED : f === 'lost' ? x[S.fate] >= ENDED : String(x[S.fate]) === f));
    const list = (s.shots || []).filter(keep);
    const rows = list.slice(0, logLimit).map(x => {
      const pm = game.pmByBegin.get(x[S.begin]), flight = x[S.end] != null ? x[S.end] - x[S.launch] : null;
      return {className: x === game.selectedShot ? 'pinned' : '', onclick: () => { selectShot(x); document.getElementById('laneChart').scrollIntoView({block: 'nearest', behavior: 'smooth'}); }, cells: [
        clockT(x[S.launch]), el('span', {}, el('i', {className: 'dot', style: `background:${playerColor(x[S.player])}`}), name(x[S.player])), fmt(x[S.v], 0), fmt(x[S.angle], 1),
        (o => el('span', {title: o.help}, el('i', {className: 'dot', style: `background:${o.color}`}), o.label))(window.shots.outcome(x, pm)), x[S.victim] != null ? name(x[S.victim]) : '', secs(flight), fmt(x[S.energy], 0),
        pm?.victim != null ? name(pm.victim) : el('span', {className: 'muted'}, '—'),
        el('span', {className: 'linkish', onclick: e => { e.stopPropagation(); if (pm) I().open('map', game.id, {seq: String(pm.sequence)}); else I().open('map', game.id, {seq: `event:${x[S.fin] ?? x[S.begin]}`}); }}, pm ? `decision #${pm.sequence} ›` : 'map ›')]};
    });
    fill(box, table(['time', 'player', 'v', 'angle', 'fate', 'victim', ['flight', 'Launch to end; for shots without an end, until they were gone'], ['energy', 'Modelled energy just before the launch'], ['aimed at', 'The player the decision predicted to hit (our bots)'], ''], rows, {className: 'log'}),
      list.length > logLimit ? el('button', {onclick: () => { logLimit += 500; renderShotLog(); }}, `Show more (${list.length - logLimit} left)`) : null,
      el('div', {className: 'note'}, `${list.length} launches`));
  }
  for (const id of ['logWho', 'logFate']) $(id).addEventListener('change', () => { logLimit = 200; renderShotLog(); });
  $('killMode').addEventListener('change', () => game && renderKills());
  $('accMode').addEventListener('change', () => game && renderAccuracyTime());
  $('energyMode').addEventListener('change', () => game && renderEnergy());
  $('shotsWho').addEventListener('change', () => game && renderShotsTime());
  window.addEventListener('resize', () => { for (const cv of document.querySelectorAll('canvas.chart')) if (cv._chart && cv.offsetParent) drawChart(cv); drawLanes(); });

  window.statsPages = {
    renderSessions: force => { if (force || !overview.length) loadSessions(); else { renderSessions(); loadSessions(); } },
    renderGame, refreshGame,
    following: () => !cursor.pinned,
    overview: () => overview,
    liveTable, statsAt, packRows, FATES, S, ENDED, clockT,
  };
})();
