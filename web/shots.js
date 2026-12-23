// Shots as the unit of explanation: what became of each launch (one outcome per launch, so shares add up to 100%),
// its story from decision to end, rolling series, and the recorded game for smooth playback. No page state: the map
// inspector and the Game stats page pass in what they loaded. Registers `window.shots`.
(() => {
  const S = {launch: 0, end: 1, player: 2, v: 3, angle: 4, fate: 5, samples: 6, begin: 7, fin: 8, victim: 9, energy: 10};
  const el = (tag, props = {}, ...kids) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) { if (v == null) continue; if (k === 'style') e.style.cssText = v; else if (k.startsWith('on')) e.addEventListener(k.slice(2), v); else e[k] = v; }
    e.append(...kids.filter(k => k != null && k !== false)); return e;
  };
  const num = v => v != null && Number.isFinite(Number(v));
  const fix = (v, n = 1) => num(v) ? Number(v).toFixed(n) : '—';
  const pct = v => !num(v) ? '—' : `${(100 * v).toFixed(v > 0 && v < .01 ? 1 : 0)}%`;

  // ---- Outcomes: key, short label, colour, what it means ----
  const OUTCOMES = [
    ['hit', 'hit a player', '#ff4d6a', 'Ended at another player.'],
    ['target_gone', 'target already dead', '#2fbf8f', 'The aim was right: the shot reaches the place the target stood. Another shot had killed it by then.'],
    ['died', 'we died, shot lost', '#9b7bff', 'The shooter was killed while the shot flew. The debris of its death took the shot\'s slot.'],
    ['map_missing', 'map: planet missing', '#ff7a2f', 'Prediction and truth part near a planet the bot had not found yet.'],
    ['map_off', 'map: planet misplaced', '#ffb07a', 'Prediction and truth part near a planet the bot had placed 2 to 10 units off.'],
    ['map_small', 'map: small errors grew', '#c9663a', 'The planet nearest the point where the paths part was placed right, so small errors probably grew over the flight.'],
    ['early', 'map: still unexplored', '#d9a0ff', 'Fewer than 8 paths had been seen on this map, so the bot was firing nearly blind.'],
    ['miss', 'aim off, cause unknown', '#ffb347', 'The shot did not reach the place the target stood. Without a truth map the viewer cannot say why.'],
    ['timing', 'timing or launch moved', '#e8d96d', 'On the true map this shot hits, so the launch moment, the launch point or the simulation differed.'],
    ['probe', 'not aimed at a player', '#9fb0c5', 'An approach or information shot: the bot predicted no hit.'],
    ['self', 'hit itself', '#ff9dcf', 'Ended at the shooter.'],
    ['evicted', 'replaced by a newer shot', '#4aa3df', 'The shooter launched 16 more times (debris included) while this shot still flew, and the newest took its slot.'],
    ['end_card', 'cut off by the end card', '#6a7a92', 'Still flying, or launched, when the end card froze the game.'],
    ['left', 'shooter disconnected', '#46536a', 'The shooter left while the shot flew.'],
    ['in_flight', 'recording stopped', '#323d4e', 'Still flying when the recording stopped.'],
    ['other', 'missed, no decision found', '#77869a', 'The shot ended without a hit and no recorded decision matches it (always so for other players).'],
  ].map(([key, label, color, help], rank) => ({key, label, color, help, rank}));
  const OUT = Object.fromEntries(OUTCOMES.map(o => [o.key, o]));
  const BY_FATE = {0: 'hit', 1: 'self', 5: 'evicted', 6: 'died', 7: 'end_card', 8: 'left', 9: 'in_flight'};
  const BY_CLASS = {target_gone: 'target_gone', early_blind: 'early', timing_mismatch: 'timing', launch_moved: 'timing', miss_no_truth: 'miss', no_predicted_hit: 'probe', we_died: 'died', hit_other: 'miss', hit: 'miss'};
  const BY_KIND = {missing_planet: 'map_missing', planet_off: 'map_off', small_errors_amplified: 'map_small'};
  // The protocol's account (fate) decides hits and lost shots; the decision's post-mortem explains the misses.
  function outcome(shot, pm) {
    const fate = BY_FATE[shot[S.fate]]; if (fate) return OUT[fate];
    if (!pm) return OUT.other;
    return OUT[(pm.class === 'map_error' ? BY_KIND[pm.cause?.kind] || 'miss' : BY_CLASS[pm.class]) || 'other'];
  }
  // Launches grouped by outcome, commonest first after the hits: [{...outcome, shots, energy}].
  function breakdown(list, pmOf) {
    const groups = new Map();
    for (const s of list) { const o = outcome(s, pmOf(s)), g = groups.get(o.key) || {...o, shots: [], energy: 0}; g.shots.push(s); g.energy += s[S.v]; groups.set(o.key, g); }
    return [...groups.values()].sort((a, b) => (b.key === 'hit') - (a.key === 'hit') || b.shots.length - a.shots.length);
  }

  // ---- The recorded game ----
  async function loadReplay(id) {
    const r = await fetch(`/api/replay?id=${id}`, {cache: 'no-store'}), data = await r.json(); if (!r.ok) throw new Error(data.error);
    const bin = atob(data.points), bytes = new Uint8Array(bin.length); for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const raw = new Uint16Array(bytes.buffer), at = k => [raw[2 * k] / data.scale - data.offset, raw[2 * k + 1] / data.scale - data.offset];
    const byFin = new Map(data.paths.map(p => [p[0], p])), players = new Map();
    for (const [ms, id, x, y] of data.positions) { if (!players.has(id)) players.set(id, []); players.get(id).push([ms, x, y]); }
    return {at, byFin, players, paths: data.paths};
  }
  const lastAt = (list, t) => { let lo = 0, hi = list.length; while (lo < hi) { const m = (lo + hi) >> 1; if (list[m][0] <= t) lo = m + 1; else hi = m; } return list[lo - 1] || null; };
  // Where a player was at Unix ms t; null before it joined or after it left.
  function positionAt(replay, player, t) { const p = lastAt(replay.players.get(Number(player)) || [], t); return p && p[1] != null ? {x: p[1], y: p[2], since: p[0]} : null; }
  // How close the path came to where `player` stood at the launch (a player only moves by respawning, so this is the
  // aim error even when the target died meanwhile): {distance, share of the flight}.
  function closest(replay, shot, t0, player) {
    const path = replay?.byFin.get(shot[S.fin]); if (!path || player == null || path[4] < 2) return null;
    const p = positionAt(replay, player, t0 + shot[S.launch]); if (!p) return null; let best = null, a = replay.at(path[3]);
    for (let k = 1; k < path[4]; k++) {
      const b = replay.at(path[3] + k), dx = b[0] - a[0], dy = b[1] - a[1], len = dx * dx + dy * dy, u = len ? Math.max(0, Math.min(1, ((p.x - a[0]) * dx + (p.y - a[1]) * dy) / len)) : 0, d = Math.hypot(p.x - a[0] - u * dx, p.y - a[1] - u * dy);
      if (!best || d < best.distance) best = {distance: d, f: (k - 1 + u) / (path[4] - 1)}; a = b;
    }
    return best;
  }

  // ---- A shot's story: headline, then what happened in order. Every line with a time seeks there. ----
  // ctx: {stats, pm, decision, replay, name(id), seek(ms since start)}
  function story(shot, ctx) {
    const {stats, pm, decision, replay, name, seek} = ctx, t0 = stats.started_at_unix_ms, o = outcome(shot, pm), launch = shot[S.launch], end = shot[S.end];
    const who = name(shot[S.player]), target = pm?.victim, victim = shot[S.victim], ended = shot[S.fin] != null;
    const near = o.key === 'hit' ? null : closest(replay, shot, t0, target), wrong = victim != null && target != null && victim !== target;
    const headline = o.key === 'hit' ? `${who} killed ${victim != null ? name(victim) : 'a player'}${wrong ? `, aiming at ${name(target)}` : ''}`
      : target != null ? `${who} missed ${name(target)}` : `${who}: ${o.label}`;
    const steps = [], step = (t, text, cls) => steps.push({t, text, cls});
    if (decision && pm) {
      const c = decision.choice || {}, alts = Array.isArray(pm.alternatives) ? pm.alternatives : [], rank = alts.findIndex(a => a.velocity === c.velocity && a.angle_degrees === c.angle_degrees);
      const plan = target != null ? `aimed at ${name(target)}${num(pm.flight_ticks) ? `, expecting a hit after ${fix(pm.flight_ticks / 60)} s` : ''}` : `fired without a predicted hit (${String(pm.reason || 'no reason recorded').toLowerCase()})`;
      step(decision.timestamp_unix_ms - t0, `Decided: ${plan}${rank >= 0 && alts.length > 1 ? `. Choice ${rank + 1} of the ${alts.length} best` : ''}`);
    }
    step(launch, `Launched at speed ${fix(shot[S.v], 0)}, ${fix(shot[S.angle], 0)}°${num(shot[S.energy]) ? `. Energy ${fix(shot[S.energy], 0)} → ${fix(Math.max(0, shot[S.energy] - shot[S.v]), 0)}` : ''}`);
    if (pm?.part_index != null && end != null && shot[S.samples] > 1 && pm.part_index < shot[S.samples]) step(launch + (end - launch) * pm.part_index / (shot[S.samples] - 1), 'Left the path the bot had predicted', 'bad');
    if (near) step(launch + near.f * (end - launch), near.distance <= 5 ? `Passed through the place ${name(target)} had stood` : `Closest to where ${name(target)} stood: ${fix(near.distance, near.distance < 20 ? 1 : 0)} units (a hit needs about 4)`);
    let gone = false; // only the target's first death matters to this shot
    for (const k of stats.kills) {
      if (k[0] < launch || k[0] > (end ?? launch) || k[4] === shot[S.fin]) continue;
      const by = k[1] === k[2] ? 'itself' : `${name(k[1])}${k[3] ? ' (debris)' : ''}`;
      if (k[2] === target) { if (!gone) step(k[0], `${name(target)} was killed by ${by} and respawned elsewhere`, 'bad'); gone = true; }
      else if (k[2] === shot[S.player]) step(k[0], `${who} was killed by ${by}`, 'bad');
    }
    if (end != null) step(end, ended ? ({0: `Hit ${victim != null ? name(victim) : 'a player'}`, 1: 'Hit the shooter', 2: 'Ended on a planet or inside the field', 3: 'Left the field', 4: 'Stopped at the 2000-tick limit'})[shot[S.fate]] : `Gone: ${o.label}. The server never reports such a path`, o.key === 'hit' ? 'good' : '');
    steps.sort((a, b) => a.t - b.t);
    return el('div', {className: 'story'},
      el('div', {className: 'storyhead'}, el('i', {className: 'dot', style: `background:${o.color}`}), el('b', {}, headline)),
      o.key === 'hit' ? null : el('p', {}, el('b', {}, `${o.label[0].toUpperCase()}${o.label.slice(1)}. `), o.help),
      el('ol', {}, ...steps.map(s => el('li', {className: s.cls || '', title: 'Go to this moment', onclick: () => seek(s.t)}, el('span', {className: 'when'}, `${s.t >= launch ? '+' : '−'}${fix(Math.abs(s.t - launch) / 1000, 2)} s`), el('span', {}, s.text)))));
  }

  // ---- Series over the game, one point per `step` ms ----
  // Accuracy of the shots resolved in the trailing window; null with fewer than `least` of them.
  function rollingAccuracy(list, dur, win, step, least = 4) {
    const ev = list.filter(s => s[S.end] != null && s[S.fate] !== 9).map(s => [s[S.end], s[S.fate] === 0 ? 1 : 0]).sort((a, b) => a[0] - b[0]), out = []; let lo = 0, hi = 0, hits = 0;
    for (let t = 0; t <= dur; t += step) { while (hi < ev.length && ev[hi][0] <= t) hits += ev[hi++][1]; while (lo < hi && ev[lo][0] <= t - win) hits -= ev[lo++][1]; out.push([t, hi - lo >= least ? hits / (hi - lo) : null]); }
    return out;
  }
  // Events per minute in the trailing window (divided by `per`, e.g. the number of bots).
  function rollingRate(times, dur, win, step, per = 1) {
    const out = []; let lo = 0, hi = 0;
    for (let t = 0; t <= dur; t += step) { while (hi < times.length && times[hi] <= t) hi++; while (lo < hi && times[lo] <= t - win) lo++; out.push([t, t < win * .3 ? null : (hi - lo) * 60000 / Math.min(win, t) / per]); }
    return out;
  }
  // Mean energy over the trailing window, averaged over the given players.
  function rollingEnergy(energy, ids, dur, win, step) {
    const series = ids.map(id => energy?.series?.[id]).filter(Boolean), every = energy?.step_ms || 1000, out = [], w = Math.max(1, Math.round(win / every));
    for (let t = 0; t <= dur; t += step) { let sum = 0, n = 0; const i = Math.floor(t / every); for (const v of series) for (let k = Math.max(0, i - w + 1); k <= i && k < v.length; k++) if (v[k] != null) { sum += v[k]; n++; } out.push([t, n ? sum / n : null]); }
    return out;
  }
  // A small line over the whole game with the moment t marked; clicking seeks.
  function spark(points, t, dur, color, {max, seek} = {}) {
    const W = 130, H = 24, top = max ?? Math.max(1e-9, ...points.map(p => p[1] ?? 0)) * 1.05, X = v => v / dur * W, Y = v => H - 1 - v / top * (H - 3), NS = 'http://www.w3.org/2000/svg';
    let d = '', pen = false; for (const [x, v] of points) { if (v == null) { pen = false; continue; } d += `${pen ? 'L' : 'M'}${X(x).toFixed(1)} ${Y(v).toFixed(1)}`; pen = true; }
    const svg = document.createElementNS(NS, 'svg'); svg.setAttribute('viewBox', `0 0 ${W} ${H}`); svg.setAttribute('preserveAspectRatio', 'none'); svg.setAttribute('class', 'spark');
    for (const [tag, attrs] of [['path', {d, fill: 'none', stroke: color, 'stroke-width': 1.4, 'vector-effect': 'non-scaling-stroke'}], ['line', {x1: X(t), x2: X(t), y1: 0, y2: H, stroke: '#ffe27a', 'stroke-width': 1.5, 'vector-effect': 'non-scaling-stroke'}]]) { const e = document.createElementNS(NS, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); svg.append(e); }
    if (seek) svg.addEventListener('click', e => { const r = svg.getBoundingClientRect(); seek((e.clientX - r.left) / r.width * dur); });
    return svg;
  }
  // "Where our shots went": one row per outcome with its share, bar and energy; onPick(key) opens those shots.
  function outcomeTable(groups, onPick, picked) {
    const total = groups.reduce((n, g) => n + g.shots.length, 0), most = Math.max(1, ...groups.map(g => g.shots.length));
    if (!total) return el('div', {className: 'note'}, 'No shots yet.');
    return el('div', {className: 'outcomes'}, ...groups.map(g => el('div', {className: `orow${picked === g.key ? ' picked' : ''}`, title: `${g.help}\n${g.shots.length} of ${total} shots, ${fix(g.energy, 0)} energy. Click to step through them.`, onclick: () => onPick(g.key, g)},
      el('span', {className: 'olabel'}, el('i', {className: 'dot', style: `background:${g.color}`}), g.label), el('span', {className: 'obar'}, el('i', {style: `width:${100 * g.shots.length / most}%;background:${g.color}`})), el('b', {}, pct(g.shots.length / total)), el('span', {className: 'ocount'}, String(g.shots.length)))));
  }
  window.shots = {S, OUT, OUTCOMES, outcome, breakdown, loadReplay, positionAt, lastAt, closest, story, rollingAccuracy, rollingRate, rollingEnergy, spark, outcomeTable, el, fix, pct};
})();
