// Games list and per-game statistics pages. The map inspector (map_viewer.js) owns routing and
// exposes `window.inspector`; this file registers `window.statsPages`.
(() => {
  const $ = id => document.getElementById(id), tip = $('tip');
  const I = () => window.inspector;
  const api = async path => { const r = await fetch(path, {cache: 'no-store'}); const d = await r.json(); if (!r.ok || d.error) throw new Error(d.error || r.statusText); return d; };
  const num = v => v != null && Number.isFinite(Number(v));
  const fmt = (v, n = 1) => num(v) ? Number(v).toFixed(n) : '—';
  const pct = v => num(v) ? `${(100 * v).toFixed(0)}%` : '—';
  const clock = ms => { if (!num(ms)) return '—'; const s = Math.round(ms / 1000); return s >= 3600 ? `${Math.floor(s / 3600)}h${String(Math.floor(s % 3600 / 60)).padStart(2, '0')}` : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; };
  const secs = ms => num(ms) ? `${(ms / 1000).toFixed(1)} s` : '—';
  const el = (tag, props = {}, ...kids) => { const e = document.createElement(tag); for (const [k, v] of Object.entries(props)) { if (k === 'style') e.style.cssText = v; else if (k.startsWith('on')) e.addEventListener(k.slice(2), v); else e[k] = v; } e.append(...kids.filter(k => k != null).map(k => k instanceof Node ? k : String(k))); return e; };
  const colors = ['#54c8ff', '#ffb45c', '#b791ff', '#7de3a1', '#ff7899', '#e8d96d', '#88a7ff', '#ffa1dc'];
  const playerColor = id => colors[Number(id) % colors.length];
  const date = ms => new Date(ms).toLocaleString(undefined, {month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'});
  const short = rev => rev ? String(rev).slice(0, 8) : '—';

  function showTip(e, lines) {
    tip.replaceChildren(...lines.map((t, k) => el('div', k ? {} : {style: 'font-weight:600'}, t)));
    tip.style.display = 'block'; tip.style.left = `${Math.min(e.clientX + 14, innerWidth - 350)}px`; tip.style.top = `${Math.min(e.clientY + 14, innerHeight - 120)}px`;
  }
  const hideTip = () => { tip.style.display = 'none'; };

  // ---- A small canvas chart: step/line series or scatter dots, hover readout, click callback ----
  function chart(cv, cfg) {
    cv._chart = cfg;
    if (!cv._wired) {
      cv._wired = true;
      cv.addEventListener('mousemove', e => { const c = cv._chart; if (!c?._geom) return; const r = cv.getBoundingClientRect(); c._hover = e.clientX - r.left; drawChart(cv); const lines = c._readout?.(e.clientX - r.left, e.clientY - r.top); if (lines?.length) showTip(e, lines); else hideTip(); });
      cv.addEventListener('mouseleave', () => { if (cv._chart) { cv._chart._hover = null; drawChart(cv); } hideTip(); });
      cv.addEventListener('click', e => { const c = cv._chart; if (!c?._geom || !c.onClick) return; const r = cv.getBoundingClientRect(); c.onClick(c._geom.invX(e.clientX - r.left), e.clientX - r.left, e.clientY - r.top); });
    }
    drawChart(cv);
  }
  function drawChart(cv) {
    const cfg = cv._chart, h = cfg.height || 220, dpr = devicePixelRatio || 1, w = cv.getBoundingClientRect().width || 600;
    cv.style.height = `${h}px`; cv.width = Math.round(w * dpr); cv.height = Math.round(h * dpr);
    const c = cv.getContext('2d'); c.setTransform(dpr, 0, 0, dpr, 0, 0); c.font = '10px ui-monospace,monospace';
    const L = 44, R = 10, T = 8, B = 20, series = cfg.series.filter(s => s.points.length);
    const xs = series.flatMap(s => s.points.map(p => p[0])), ys = series.flatMap(s => s.points.map(p => p[1])).filter(Number.isFinite);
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
    for (const l of cfg.hlines || []) { c.strokeStyle = l.color || '#8799af'; c.setLineDash([4, 4]); c.beginPath(); c.moveTo(L, Y(l.y)); c.lineTo(w - R, Y(l.y)); c.stroke(); c.setLineDash([]); if (l.label) { c.fillStyle = l.color || '#8799af'; c.fillText(l.label, L + 4, Y(l.y) - 3); } }
    for (const s of series) {
      if (s.dots) { for (const p of s.points) { c.beginPath(); c.arc(X(p[0]), Y(p[1]), p[3] || 3, 0, 7); c.fillStyle = p[2] || s.color; c.globalAlpha = .85; c.fill(); c.globalAlpha = 1; } continue; }
      c.strokeStyle = s.color; c.lineWidth = s.width || 1.6; c.setLineDash(s.dash || []); c.beginPath(); let prev = null;
      for (const p of s.points) { if (!Number.isFinite(p[1])) { prev = null; continue; } const x = X(p[0]), y = Y(p[1]); if (!prev) c.moveTo(x, y); else if (s.step) { c.lineTo(x, prev[1]); c.lineTo(x, y); } else c.lineTo(x, y); prev = [x, y]; }
      c.stroke(); c.setLineDash([]);
    }
    if (cfg._hover != null && cfg._hover >= L) { c.strokeStyle = '#ffe27a66'; c.beginPath(); c.moveTo(cfg._hover, T); c.lineTo(cfg._hover, h - B); c.stroke(); }
    cfg._readout = cfg.readout ? (px, py) => cfg.readout(cfg._geom.invX(px), px, py) : (px => {
      const x = cfg._geom.invX(px), lines = [(cfg.xFmt || (v => fmt(v, 0)))(x)];
      for (const s of series) { if (s.dots) continue; let best = null; for (const p of s.points) if (p[0] <= x) best = p; else break; if (best) lines.push(`${s.label}: ${(cfg.yFmt || (v => fmt(v, 1)))(best[1])}`); }
      return lines;
    });
  }
  function legend(node, items) { node.replaceChildren(...items.map(([label, color, dash]) => el('span', {}, el('i', {style: `background:${dash ? 'transparent' : color};${dash ? `border:1px dashed ${color};` : ''}`}), label))); }
  // A stacked horizontal bar; segments [key, count, color, label]. Click handler receives the key.
  function hbar(segments, total, onClick) {
    const bar = el('div', {className: 'hbar'});
    for (const [key, n, color, label] of segments) { if (!(n > 0)) continue; const seg = el('i', {style: `width:${100 * n / total}%;background:${color};${onClick ? 'cursor:pointer' : ''}`, title: `${label}: ${n} (${pct(n / total)})`}); if (onClick) seg.addEventListener('click', () => onClick(key)); bar.append(seg); }
    return bar;
  }
  function table(headers, rows, opts = {}) {
    const t = el('table', {className: `table ${opts.className || ''}`}), head = el('tr');
    headers.forEach((h, i) => { const label = Array.isArray(h) ? h[0] : h, th = el('th', {title: Array.isArray(h) ? h[1] : ''}, label + (opts.sort?.col === i ? (opts.sort.dir > 0 ? ' ▲' : ' ▼') : '')); if (opts.onSort) { th.style.cursor = 'pointer'; th.addEventListener('click', () => opts.onSort(i)); } head.append(th); });
    t.append(head);
    for (const r of rows) { const tr = el('tr', {className: r.className || ''}); for (const cell of r.cells) tr.append(cell instanceof Node && cell.tagName === 'TD' ? cell : el('td', {}, cell)); if (r.onclick) { tr.classList.add('row'); tr.addEventListener('click', r.onclick); } if (r.title) tr.title = r.title; t.append(tr); }
    return t;
  }
  const card = (label, value, sub, cls = '', title = '') => el('div', {className: `card ${cls}`, title}, el('small', {}, label), el('b', {}, value), sub ? el('span', {}, sub) : null);
  // replaceChildren that skips absent (null) parts.
  const fill = (node, ...kids) => node.replaceChildren(...kids.filter(k => k != null));

  // ---- Games list ----
  let overview = [], pollTimer = null, sort = {col: 0, dir: -1}, collapsed = new Set();
  const G = r => r.game || {};
  const minutes = r => (G(r).duration_ms || 0) / 60000;
  const isStub = r => !r.pending && (G(r).duration_ms == null || G(r).duration_ms < 20000 || (G(r).all_shots ?? 0) < 10);
  const kpm = r => G(r).kills_per_min_per_bot;
  const dpm = r => minutes(r) > 0 && G(r).bots ? G(r).deaths / minutes(r) / G(r).bots : null;
  const kd = r => G(r).deaths > 0 ? G(r).kills / G(r).deaths : null;
  const missing = r => r.last?.accuracy?.missing_planets;
  const TREND = {kpm: [kpm, v => fmt(v, 1)], accuracy: [r => G(r).accuracy, pct], kd: [kd, v => fmt(v, 2)], dpm: [dpm, v => fmt(v, 1)], missing: [missing, v => fmt(v, 0)]};

  function shownRows() {
    const kind = $('sessionKind').value, rev = $('sessionRevision').value;
    return overview.filter(r => (kind === 'history' ? r.kind === 'scenario' : r.latest_revision && (kind === 'all' || r.kind === kind))
      && (!rev || short(r.revision) === rev) && !($('hideShort').checked && isStub(r)));
  }
  async function loadSessions(force) {
    clearTimeout(pollTimer);
    try {
      const data = await api('/api/overview'); overview = data.captures;
      $('sessionPending').textContent = data.pending ? `computing statistics for ${data.pending} older capture${data.pending === 1 ? '' : 's'}…` : '';
      if (data.pending && !$('sessions').hidden) pollTimer = setTimeout(loadSessions, 1500);
      fillRevisions(); renderSessions();
    } catch (e) { $('sessionPending').textContent = e.message; }
  }
  function fillRevisions() {
    const select = $('sessionRevision'), old = select.value, revs = new Map();
    for (const r of overview) { const k = short(r.revision); if (k === '—') continue; const e = revs.get(k) || {n: 0, id: 0, ms: 0}; e.n++; e.id = Math.max(e.id, r.id); e.ms = Math.max(e.ms, r.started_at_unix_ms); revs.set(k, e); }
    select.replaceChildren(el('option', {value: ''}, 'all'), ...[...revs].sort((a, b) => b[1].id - a[1].id).map(([k, e]) => el('option', {value: k}, `${k} · ${e.n} · ${date(e.ms)}`)));
    select.value = [...revs.keys()].includes(old) ? old : '';
  }
  function renderSessions() {
    const rows = shownRows(), withGame = rows.filter(r => r.game);
    // Pooled numbers over the shown games: rates weight every bot-minute equally.
    const sum = f => withGame.reduce((s, r) => s + (f(r) || 0), 0);
    const botMin = sum(r => minutes(r) * (G(r).bots || 0)), kills = sum(r => G(r).kills), deaths = sum(r => G(r).deaths), shots = sum(r => G(r).shots), hits = sum(r => G(r).hits);
    const truth = rows.filter(r => r.last?.accuracy), mid = a => { const s = a.filter(num).sort((x, y) => x - y); return s.length ? (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2 : null; };
    const opponents = withGame.filter(r => G(r).opponents > 0);
    fill($('sessionCards'),
      card('Games', String(rows.length), `${clock(sum(r => G(r).duration_ms))} played${rows.length - withGame.length ? ` · ${rows.length - withGame.length} pending` : ''}`),
      card('Kills / min per bot', fmt(botMin ? kills / botMin : null, 1), `${kills} kills in ${fmt(botMin, 0)} bot-minutes`, 'good', 'Pooled over the shown games: our kills divided by bot-minutes played.'),
      card('Accuracy', pct(shots ? hits / shots : null), `${hits} hits of ${shots} launches`, '', 'Opponent hits divided by every deliberate launch (lost shots count as misses).'),
      card('K/D', fmt(deaths ? kills / deaths : null, 2), `${deaths} deaths`),
      card('Deaths / min per bot', fmt(botMin ? deaths / botMin : null, 1), '', 'bad'),
      opponents.length ? card('Opponent kills / min', fmt(opponents.reduce((s, r) => s + (G(r).opponent_kills || 0), 0) / Math.max(1e-9, opponents.reduce((s, r) => s + minutes(r), 0)), 1), `${opponents.length} games with other players`) : null,
      truth.length ? card('Missing planets (end)', fmt(mid(truth.map(missing)), 0), `median over ${truth.length} games with a truth map · centre err ${fmt(mid(truth.map(r => r.last.accuracy.median_center_error)), 2)}`) : null,
    );
    renderTrend(rows);
    renderSessionTable(rows);
  }
  function revColor(rev, revs) { const i = revs.indexOf(short(rev)); return i < 0 ? '#8799af' : colors[i % colors.length]; }
  function renderTrend(rows) {
    const [value, f] = TREND[$('trendMetric').value], chrono = rows.filter(r => r.game).sort((a, b) => a.started_at_unix_ms - b.started_at_unix_ms);
    const revs = [...new Set(chrono.map(r => short(r.revision)))].reverse();
    const maxMin = Math.max(1, ...chrono.map(minutes));
    const points = chrono.map((r, i) => [i, value(r), revColor(r.revision, revs), 2 + 4 * Math.sqrt(minutes(r) / maxMin), r]).filter(p => num(p[1]));
    chart($('trend'), {series: [{label: 'games', dots: true, points}], yMin: 0, yFmt: f, xFmt: v => chrono[Math.round(v)] ? date(chrono[Math.round(v)].started_at_unix_ms) : '', empty: 'no games with statistics yet',
      readout: x => { const p = points.reduce((b, p) => !b || Math.abs(p[0] - x) < Math.abs(b[0] - x) ? p : b, null); if (!p) return []; const r = p[4]; return [`Game #${r.id} · ${date(r.started_at_unix_ms)}`, `${$('trendMetric').selectedOptions[0].text}: ${f(p[1])}`, `${G(r).bots} bots · ${clock(G(r).duration_ms)} · rev ${short(r.revision)}`, String(r.name || '')]; },
      onClick: x => { const p = points.reduce((b, p) => !b || Math.abs(p[0] - x) < Math.abs(b[0] - x) ? p : b, null); if (p) I().open('game', p[4].id); }});
    legend($('trendLegend'), revs.slice(0, 12).map(rv => [rv, revColor(rv, revs)]));
  }
  const COLS = [['#'], ['started'], ['map', 'Map index within its client session'], ['bots'], ['length'], ['k/min/bot', 'Our kills per minute per bot'], ['kills'], ['deaths'], ['K/D'], ['accuracy', 'Opponent hits / launches'], ['launches', 'Deliberate launches of all players'], ['planets', 'Estimated / truth / missing at the last decision'], ['centre err', 'Median centre error of matched planets at the last decision'], ['search'], ['rev'], ['']];
  const SORT_VALUE = [r => r.id, r => r.started_at_unix_ms, r => r.session?.map_index, r => G(r).bots, r => G(r).duration_ms, kpm, r => G(r).kills, r => G(r).deaths, kd, r => G(r).accuracy, r => G(r).all_shots, missing, r => r.last?.accuracy?.median_center_error, r => r.last?.search_state, r => r.revision, () => 0];
  function sessionCells(r, maxKpm) {
    const a = r.last?.accuracy, g = G(r), bar = el('td', {className: 'bar'});
    if (num(kpm(r))) { bar.append(el('div', {style: 'display:flex;gap:6px;align-items:center;justify-content:flex-end'}, fmt(kpm(r), 1), el('div', {className: 'hbar', style: 'width:60px'}, el('i', {style: `width:${100 * kpm(r) / maxKpm}%;background:#7de3a1`})))); } else bar.append(r.pending ? '…' : '—');
    const map = el('span', {className: 'linkish', title: 'Open the map inspector', onclick: e => { e.stopPropagation(); I().open('map', r.id); }}, 'map ›');
    return [String(r.id), date(r.started_at_unix_ms), r.session ? String(r.session.map_index) : '—', g.bots != null ? `${g.bots}${g.opponents ? ` + ${g.opponents}` : ''}` : '—', clock(g.duration_ms), bar, fmt(g.kills, 0), fmt(g.deaths, 0), fmt(kd(r), 2), pct(g.accuracy), fmt(g.all_shots, 0),
      r.last ? `${r.last.planets ?? '—'}${a ? ` / ${a.actual_planets} / ${a.missing_planets}` : ''}` : '—', a ? fmt(a.median_center_error, 2) : '—', r.last?.search_state?.replaceAll('_', ' ') ?? '—', short(r.revision), map];
  }
  function renderSessionTable(rows) {
    const maxKpm = Math.max(1e-9, ...rows.map(kpm).filter(num)), node = $('sessionTable'), out = [];
    const open = r => () => I().open('game', r.id);
    const title = r => `${r.name || ''}${r.host ? ` · ${r.host}` : ''}${r.ended_by ? ` · ended by ${r.ended_by}` : ''}`;
    if ($('groupSessions').checked) {
      const groups = new Map();
      for (const r of rows) { const k = r.session?.id || `capture-${r.id}`; if (!groups.has(k)) groups.set(k, []); groups.get(k).push(r); }
      for (const [k, list] of [...groups].sort((a, b) => Math.max(...b[1].map(r => r.id)) - Math.max(...a[1].map(r => r.id)))) {
        list.sort((a, b) => (a.session?.map_index ?? 0) - (b.session?.map_index ?? 0));
        if (list.length > 1 || list[0].session) {
          const gm = list.filter(r => r.game), botMin = gm.reduce((s, r) => s + minutes(r) * G(r).bots, 0), kills = gm.reduce((s, r) => s + G(r).kills, 0), shots = gm.reduce((s, r) => s + G(r).shots, 0), hits = gm.reduce((s, r) => s + G(r).hits, 0);
          const head = el('td', {colSpan: COLS.length}, `${collapsed.has(k) ? '▸' : '▾'} ${date(list[0].started_at_unix_ms)} · ${list[0].name || 'session'} · ${list.length} map${list.length === 1 ? '' : 's'} · ${clock(gm.reduce((s, r) => s + G(r).duration_ms, 0))} · ${fmt(botMin ? kills / botMin : null, 1)} kills/min/bot · accuracy ${pct(shots ? hits / shots : null)} · rev ${short(list[0].revision)}`);
          out.push({className: 'session-head', cells: [head], onclick: () => { collapsed.has(k) ? collapsed.delete(k) : collapsed.add(k); renderSessionTable(shownRows()); }});
          if (collapsed.has(k)) continue;
        }
        for (const r of list) out.push({cells: sessionCells(r, maxKpm), onclick: open(r), title: title(r)});
      }
      node.replaceWith(table(COLS.map(c => c.length > 1 ? c : c[0]), out)); $('sessionTable')?.remove();
    } else {
      const v = SORT_VALUE[sort.col], sorted = [...rows].sort((a, b) => { const x = v(a), y = v(b); if (x == null && y == null) return 0; if (x == null) return 1; if (y == null) return -1; return (x < y ? -1 : x > y ? 1 : 0) * sort.dir; });
      node.replaceWith(table(COLS.map(c => c.length > 1 ? c : c[0]), sorted.map(r => ({cells: sessionCells(r, maxKpm), onclick: open(r), title: title(r)})), {sort, onSort: i => { sort = {col: i, dir: sort.col === i ? -sort.dir : -1}; renderSessionTable(shownRows()); }}));
    }
    document.querySelector('#sessions .panel:last-child table').id = 'sessionTable';
  }
  for (const id of ['sessionKind', 'sessionRevision', 'hideShort', 'groupSessions']) $(id).addEventListener('change', renderSessions);
  $('trendMetric').addEventListener('change', () => renderTrend(shownRows()));

  // ---- One game ----
  let gameToken = 0, game = null;
  const OUTCOMES = [['hits', 'opponent hit', '#ff4d6a'], ['self_hits', 'self hit', '#ff9dcf'], ['planet', 'planet', '#ffb347'], ['escaped', 'left the field', '#dfe6f0'], ['limit', 'trace limit', '#b98cff'], ['no_end', 'no end (evicted / shooter died)', '#4a5a70']];
  const REASON_COLORS = {Hit: '#4f9bff', Approach: '#7de3a1', Information: '#e8d96d', low_energy: '#3a4a60', all_hits_doomed: '#8a6d2a', own_hit_pending: '#6a5a8a', no_target: '#5a6a7a', not_recorded: '#2c3a4d'};
  const REASON_LABELS = {Hit: 'shot: predicted hit', Approach: 'shot: approach', Information: 'shot: information', low_energy: 'wait: low energy', all_hits_doomed: 'wait: every hit doomed', own_hit_pending: 'wait: own hit pending', no_target: 'wait: no target', not_recorded: 'wait: reason not recorded'};

  async function renderGame(id) {
    const token = ++gameToken; game = null;
    $('gameHeader').replaceChildren(el('span', {className: 'note'}, `Loading game #${id}…`));
    for (const n of ['gameCards', 'scoreboard', 'causeBars', 'decisionBars', 'outcomeBars', 'accuracyPanels', 'killMatrix']) $(n).replaceChildren();
    let stats; try { stats = await api(`/api/game-stats?id=${id}`); } catch (e) { $('gameHeader').replaceChildren(el('span', {className: 'note'}, e.message)); return; }
    if (token !== gameToken) return;
    game = {id, stats, decisions: null, pm: null};
    const decisions = api(`/api/decisions?id=${id}`).then(d => { if (token === gameToken) { game.decisions = d.decisions; renderLearning(); renderCards(); renderCauses(); } }).catch(() => {});
    api(`/api/postmortem?id=${id}`).then(d => { if (token === gameToken) { game.pm = d.decisions; decisions.then(renderCauses); } }).catch(() => { if (token === gameToken) $('causeBars').replaceChildren(el('div', {className: 'note'}, 'Post-mortems unavailable.')); });
    if (!overview.length) await loadSessions().catch(() => {});
    if (token !== gameToken) return;
    renderHeader(); renderCards(); renderScoreboard(); renderKills(); renderLearning(); renderDecisionMix(); renderOutcomes(); renderEnergy(); renderAccuracy(); renderMatrix();
    if (!game.pm) $('causeBars').replaceChildren(el('div', {className: 'note'}, 'Analysing every decision… (the first look at a long game takes a while)'));
  }
  const name = id => { const p = game.stats.players.find(p => String(p.id) === String(id)); return p?.name ? `${id} ${p.name}` : `player ${id}`; };
  const ours = () => game.stats.players.filter(p => p.ours);
  function renderHeader() {
    const s = game.stats, m = s.metadata || {}, row = overview.find(r => r.id === game.id), sess = m.session;
    const siblings = sess ? overview.filter(r => r.session?.id === sess.id).sort((a, b) => a.session.map_index - b.session.map_index) : [];
    const at = siblings.findIndex(r => r.id === game.id), prev = siblings[at - 1], next = siblings[at + 1];
    const facts = [`Game #${game.id}`, m.client_name, sess ? `map ${sess.map_index} of session ${date(Number(String(sess.id).split('-')[0]) || s.started_at_unix_ms)}` : null, m.host, `rev ${short(m.build?.git_revision)}${m.build?.source_changes ? ' (dirty)' : ''}`, date(s.started_at_unix_ms), clock(s.duration_ms), m.map?.ended_by ? `ended by ${m.map.ended_by}` : null, s.truth ? 'truth map disclosed' : 'blind (no truth map)'].filter(Boolean);
    fill($('gameHeader'), el('b', {}, facts[0]), el('span', {}, facts.slice(1).join(' · ')),
      el('button', {onclick: () => I().open('map', game.id)}, 'Open map inspector ›'),
      prev ? el('button', {onclick: () => I().open('game', prev.id), title: `Game #${prev.id}`}, '‹ previous map') : null,
      next ? el('button', {onclick: () => I().open('game', next.id), title: `Game #${next.id}`}, 'next map ›') : null,
      row?.pending ? el('span', {className: 'note'}, 'statistics still computing') : null);
  }
  function renderCards() {
    if (!game) return;
    const s = game.stats, us = ours(), min = s.duration_ms / 60000, sum = k => us.reduce((t, p) => t + (p[k] || 0), 0);
    const kills = sum('kills'), deaths = sum('deaths'), shots = sum('shots'), hits = sum('hits');
    const lives = us.map(p => p.median_life_ms).filter(num).sort((a, b) => a - b), caps = Object.values(s.energy).map(e => e.cap_share).filter(num);
    const others = s.players.filter(p => !p.ours && p.shots > 0), last = game.decisions?.at(-1)?.accuracy;
    fill($('gameCards'),
      card('Kills / min per bot', fmt(us.length && min ? kills / min / us.length : null, 1), `${us.length} bot${us.length === 1 ? '' : 's'} · ${fmt(min ? kills / min : null, 1)} kills/min together`, 'good'),
      card('Kills', String(kills), `${sum('debris_kills')} by debris`),
      card('Deaths', String(deaths), `${sum('self_kills')} self-kills`, 'bad'),
      card('K/D', fmt(deaths ? kills / deaths : null, 2)),
      card('Accuracy', pct(shots ? hits / shots : null), `${hits} hits / ${shots} launches · ${pct(sum('finished') ? hits / sum('finished') : null)} of finished`, '', 'Opponent hits by every deliberate launch; the second number leaves out launches without an end.'),
      card('Median life', secs(lives[(lives.length - 1) >> 1]), 'completed lives only'),
      caps.length ? card('Time at energy cap', pct(caps.reduce((a, b) => a + b, 0) / caps.length), 'mean over bots: energy wasted', caps.some(c => c > .05) ? 'bad' : '') : null,
      others.length ? card('Opponents', String(others.length), `${others.reduce((t, p) => t + p.kills, 0)} kills · best ${fmt(Math.max(...others.map(p => p.kills_per_min)), 1)}/min`) : null,
      last ? card('Map at the end', `${last.missing_planets} missing`, `${last.matched_planets} of ${last.actual_planets} matched · centre err ${fmt(last.median_center_error, 2)}`, last.missing_planets ? 'bad' : 'good') : null,
    );
  }
  let boardSort = {col: 1, dir: -1};
  function renderScoreboard() {
    const cols = [['player'], ['kills'], ['deaths'], ['K/D'], ['k/min'], ['launches'], ['hits'], ['accuracy', 'Opponent hits / launches'], ['planet'], ['escaped'], ['no end', 'Launches without an observed end: evicted from a full shot table, or removed when the shooter died'], ['self-kills'], ['debris kills'], ['median life'], ['first kill'], ['best streak'], ['energy spent'], ['dist / shot']];
    const val = [p => p.id, p => p.kills, p => p.deaths, p => p.deaths ? p.kills / p.deaths : null, p => p.kills_per_min, p => p.shots, p => p.hits, p => p.accuracy, p => p.planet, p => p.escaped, p => p.no_end, p => p.self_kills, p => p.debris_kills, p => p.median_life_ms, p => p.first_kill_ms, p => p.best_streak, p => p.energy_spent, p => p.finished && p.distance != null ? p.distance / p.finished : null];
    const players = [...game.stats.players].filter(p => p.shots || p.kills || p.deaths).sort((a, b) => { const x = val[boardSort.col](a), y = val[boardSort.col](b); return ((x ?? -1) < (y ?? -1) ? -1 : (x ?? -1) > (y ?? -1) ? 1 : 0) * boardSort.dir; });
    const swatch = p => el('span', {}, el('i', {className: 'dot', style: `background:${playerColor(p.id)}`}), name(p.id));
    $('scoreboard').replaceWith(Object.assign(table(cols.map(c => c.length > 1 ? c : c[0]), players.map(p => ({className: p.ours ? 'ours' : '', cells: [swatch(p), p.kills, p.deaths, fmt(p.deaths ? p.kills / p.deaths : null, 2), fmt(p.kills_per_min, 1), p.shots, p.hits, pct(p.accuracy), p.planet, p.escaped, p.no_end, p.self_kills, p.debris_kills, secs(p.median_life_ms), secs(p.first_kill_ms), p.best_streak, fmt(p.energy_spent, 0), fmt(val[17](p), 0)]})), {sort: boardSort, onSort: i => { boardSort = {col: i, dir: boardSort.col === i ? -boardSort.dir : -1}; renderScoreboard(); }}), {id: 'scoreboard'}));
  }
  const tFmt = v => clock(v * 1000);
  function renderKills() {
    const s = game.stats, dur = s.duration_ms / 1000, players = s.players.filter(p => p.kills > 0 || p.ours);
    const series = players.map(p => { let n = 0; const pts = [[0, 0]]; for (const k of s.kills) if (k[1] === p.id && k[2] !== p.id) pts.push([k[0] / 1000, ++n]); pts.push([dur, n]); return {label: name(p.id), color: playerColor(p.id), points: pts, step: true, width: p.ours ? 2 : 1.2, dash: p.ours ? [] : [4, 3]}; });
    chart($('killChart'), {series, xMin: 0, xMax: dur, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, 0), onClick: x => { let best = null; for (const k of s.kills) if (!best || Math.abs(k[0] / 1000 - x) < Math.abs(best[0] / 1000 - x)) best = k; if (best) I().open('map', game.id, {seq: `event:${best[4]}`}); }});
    legend($('killLegend'), players.map(p => [`${name(p.id)} ${p.kills}`, playerColor(p.id), !p.ours]));
  }
  function renderLearning() {
    const d = game?.decisions; if (!d) { chart($('learnChart'), {series: [], empty: 'loading decisions…'}); return; }
    const t0 = game.stats.started_at_unix_ms, x = r => (r.timestamp_unix_ms - t0) / 1000, truth = d.find(r => r.accuracy)?.accuracy?.actual_planets;
    const series = [{label: 'estimated planets', color: '#ffc45b', points: d.map(r => [x(r), r.map_planets]), step: true}];
    if (truth) series.push({label: 'missing truth planets', color: '#ff4d6a', points: d.filter(r => r.accuracy).map(r => [x(r), r.accuracy.missing_planets]), step: true});
    const lagged = d.filter(r => r.lag?.paths >= 2).length;
    chart($('learnChart'), {series, xMin: 0, xMax: game.stats.duration_ms / 1000, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, 0), hlines: truth ? [{y: truth, label: `${truth} truth planets`, color: '#60dcff'}] : [],
      onClick: t => { let best = null; for (const r of d) if (!best || Math.abs(x(r) - t) < Math.abs(x(best) - t)) best = r; if (best) I().open('map', game.id, {seq: String(best.sequence)}); }});
    legend($('learnLegend'), [['estimated planets', '#ffc45b'], ...(truth ? [['missing truth planets', '#ff4d6a'], ['truth count', '#60dcff', true]] : []), [`${lagged} of ${d.length} decisions read a belief ≥ 2 paths behind`, '#ff5cc8']]);
  }
  function causeKey(r) { return r.class === 'map_error' ? `map_error:${r.cause?.kind || '?'}` : r.class; }
  function causeLabel(key) { const ins = I(), [cls, kind] = key.split(':'); return kind ? `map error: ${(ins.MAP_ERROR_KINDS[kind] || kind).replace('a planet ', 'planet ')}` : (ins.CAUSES[cls] || ins.CAUSES.unknown).label; }
  function causeColor(key) { const ins = I(), [cls, kind] = key.split(':'); const base = (ins.CAUSES[cls] || ins.CAUSES.unknown).color; return kind === 'planet_off' ? '#ffb07a' : kind === 'small_errors_amplified' ? '#c9663a' : base; }
  function renderCauses() {
    const box = $('causeBars'); if (!game?.pm || !game.decisions) return;
    const bot = new Map(game.decisions.map(d => [d.sequence, d.bot_name])), byBot = new Map();
    for (const r of game.pm) { const b = bot.get(r.sequence) || '?'; if (!byBot.has(b)) byBot.set(b, []); byBot.get(b).push(r); }
    const order = ['hit', 'hit_other', 'target_gone', 'map_error:missing_planet', 'map_error:planet_off', 'map_error:small_errors_amplified', 'early_blind', 'timing_mismatch', 'launch_moved', 'miss_no_truth', 'we_died', 'no_fin', 'not_fired', 'no_predicted_hit', 'wait', 'unknown'];
    const keys = new Set(), rows = [];
    const showWaits = $('causeWaits')?.checked ?? false;
    for (const [b, list] of [...byBot].sort()) {
      const counts = new Map(); for (const r of list) { if (!showWaits && r.class === 'wait') continue; const k = causeKey(r); counts.set(k, (counts.get(k) || 0) + 1); keys.add(k); }
      const total = [...counts.values()].reduce((a, c) => a + c, 0), predicted = list.filter(r => r.victim != null && !['not_fired'].includes(r.class)).length, hit = list.filter(r => r.class === 'hit').length;
      const segs = [...counts].sort((a, b) => (order.indexOf(a[0]) + 99 * (order.indexOf(a[0]) < 0)) - (order.indexOf(b[0]) + 99 * (order.indexOf(b[0]) < 0))).map(([k, n]) => [k, n, causeColor(k), causeLabel(k)]);
      rows.push(el('div', {style: 'margin:6px 0'}, el('div', {className: 'note', style: 'margin:0 0 2px'}, `${b} · ${total} decisions · predicted hits fired ${predicted}, hit ${hit} (${pct(predicted ? hit / predicted : null)})`),
        hbar(segs, total, key => { const first = list.find(r => causeKey(r) === key); I().open('map', game.id, {jump: `class:${key}`, bot: b, seq: first ? String(first.sequence) : undefined}); })));
    }
    const toggle = el('label', {style: 'font-size:11px'}, el('input', {type: 'checkbox', id: 'causeWaits', checked: showWaits, onchange: renderCauses}), ' include waits');
    const leg = el('div', {className: 'stack-legend'}); legend(leg, order.filter(k => keys.has(k)).concat([...keys].filter(k => !order.includes(k))).map(k => [causeLabel(k), causeColor(k)]));
    box.replaceChildren(toggle, ...rows, leg);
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
    for (const p of players.sort((a, b) => b.ours - a.ours || a.id - b.id)) rows.push(el('div', {style: 'margin:6px 0'}, el('div', {className: 'note', style: 'margin:0 0 2px'}, `${name(p.id)} · ${p.shots} launches · ${pct(p.accuracy)} hit`), hbar(OUTCOMES.map(([k, label, color]) => [k, p[k], color, label]), p.shots)));
    const leg = el('div', {className: 'stack-legend'}); legend(leg, OUTCOMES.map(([, label, color]) => [label, color]));
    $('outcomeBars').replaceChildren(...rows, leg);
  }
  function renderEnergy() {
    const s = game.stats, entries = Object.entries(s.energy);
    const series = entries.map(([b, e]) => ({label: b, color: playerColor(s.bots[b] ?? 0), points: e.points.map(p => [p[0] / 1000, p[1]])}));
    const peak = Math.max(0, ...series.flatMap(s => s.points.map(p => p[1])));
    chart($('energyChart'), {series, xMin: 0, xMax: s.duration_ms / 1000, yMin: 0, xFmt: tFmt, yFmt: v => fmt(v, 0), hlines: peak > 120 ? [{y: 200, label: 'cap', color: '#ff4d6a'}] : [], empty: 'no energy reports recorded'});
    legend($('energyLegend'), entries.map(([b, e]) => [`${b} · mean ${fmt(e.mean, 0)} · at cap ${pct(e.cap_share)}`, playerColor(s.bots[b] ?? 0)]));
  }
  function renderAccuracy() {
    const s = game.stats, us = ours(), others = s.players.filter(p => !p.ours && p.shots > 0);
    const groups = [...us.map(p => [name(p.id), [p], playerColor(p.id)]), ...(others.length ? [['opponents', others, '#8799af']] : [])];
    const panels = [['by_quarter', 'quarters', ['Q1', 'Q2', 'Q3', 'Q4'], 'Accuracy by quarter of the game (by launch time)'], ['by_speed', 'by_speed', ['< 10', '10–20', '≥ 20'], 'Accuracy by launch speed'], ['by_flight', 'by_flight', ['< 100', '100–300', '≥ 300'], 'Accuracy by flight length (path samples ≈ ticks)'], ['by_distance', 'by_distance', ['< 500', '500–1500', '≥ 1500'], 'Accuracy by flight distance (world units)']];
    $('accuracyPanels').replaceChildren(...panels.map(([, key, labels, title]) => {
      const rows = labels.map((label, i) => ({cells: [label, ...groups.map(([, list, color]) => { const shots = list.reduce((t, p) => t + (p[key]?.[i]?.shots || 0), 0), hits = list.reduce((t, p) => t + (p[key]?.[i]?.hits || 0), 0); const td = el('td', {title: `${hits} hits of ${shots}`}, shots ? `${pct(hits / shots)} · ${shots}` : '—'); if (shots) td.style.background = `linear-gradient(90deg, ${color}33 ${100 * hits / shots}%, transparent 0)`; return td; })]}));
      return el('div', {className: 'panel'}, el('h3', {}, title), table(['', ...groups.map(g => g[0])], rows));
    }));
  }
  function renderMatrix() {
    const s = game.stats, ids = s.players.filter(p => p.kills || p.deaths).map(p => p.id), count = new Map();
    for (const k of s.kills) { const key = `${k[1]}:${k[2]}`; count.set(key, (count.get(key) || 0) + 1); }
    const max = Math.max(1, ...count.values());
    const rows = ids.map(a => ({cells: [name(a), ...ids.map(b => { const n = count.get(`${a}:${b}`) || 0, td = el('td', {title: `${name(a)} killed ${name(b)} ${n}×`}, n ? String(n) : '·'); if (n) td.style.background = `rgba(${a === b ? '255,157,207' : '255,77,106'},${.15 + .6 * n / max})`; return td; })]}));
    $('killMatrix').replaceChildren(ids.length ? table(['killer ↓ / victim →', ...ids.map(name)], rows, {className: 'matrix'}) : el('div', {className: 'note'}, 'No kills recorded.'));
  }
  window.addEventListener('resize', () => { for (const cv of document.querySelectorAll('canvas.chart')) if (cv._chart && cv.offsetParent) drawChart(cv); });

  window.statsPages = {
    renderSessions: force => { if (force || !overview.length) loadSessions(force); else { renderSessions(); loadSessions(); } },
    renderGame,
    overview: () => overview,
  };
})();
