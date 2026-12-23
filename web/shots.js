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
    ['died', 'lost to our deaths', '#9b7bff', 'The shooter died while the shot flew, usually twice. Each death launches 10 debris shots into the shooter\'s 16 slots, so a new shot normally outlives the first death and is overwritten by the second.'],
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
    ['in_flight', 'still flying at the end', '#323d4e', 'Still in the air at the last recorded event.'],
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
  // ---- Could the bot have known? For shots lost to a death: the kill that cost the shot, and what the bot's forecast of
  // the shots in flight said about it when it decided. Null when the kill or the forecast is not on record. ----
  const FORESIGHT = {
    late: ['fatal shot came later', 'The shot that did it was launched after the bot had decided, so no forecast could include it.'],
    missed: ['fatal shot not foreseen', 'The shot that did it was already flying when the bot decided, but the bot did not predict that it would hit.'],
    seen: ['foreseen', 'The bot had predicted this kill when it decided, and fired anyway.'],
  };
  function fatalKill(shot, key, pm, stats) {
    if (key === 'died') return stats.kills.findLast(k => k[2] === shot[S.player] && k[0] > shot[S.launch] && k[0] <= shot[S.end] + 30);
    if (key === 'target_gone' && pm?.decided_ms != null) return stats.kills.find(k => k[2] === pm.victim && k[0] >= pm.decided_ms - stats.started_at_unix_ms && k[0] <= shot[S.end]);
  }
  function foresight(shot, pm, stats) {
    const kill = fatalKill(shot, outcome(shot, pm).key, pm, stats); if (!kill || kill[5] == null || pm?.decided_ms == null) return null;
    const begun = stats.started_at_unix_ms + kill[5]; let key = 'late', chance = null;
    if (begun <= pm.decided_ms) {
      if (!pm.threats) return null;
      const threat = pm.threats.find(t => t[0] === kill[2] && t[1] === kill[1] && Math.abs(t[2] - begun) <= 2); key = threat ? 'seen' : 'missed'; chance = threat?.[3];
    }
    return {key, label: FORESIGHT[key][0], help: FORESIGHT[key][1], kill, chance, own: kill[1] !== kill[2] && Object.values(stats.bots || {}).includes(kill[1])};
  }
  // Launches grouped by outcome, commonest first after the hits: [{...outcome, shots, energy, split}]; `split` divides the
  // shots lost to a death by `foresight`, keyed `outcome:foresight`.
  function breakdown(list, pmOf, stats) {
    const groups = new Map();
    for (const s of list) {
      const o = outcome(s, pmOf(s)), g = groups.get(o.key) || {...o, shots: [], energy: 0, split: []}; g.shots.push(s); g.energy += s[S.v]; groups.set(o.key, g);
      const f = foresight(s, pmOf(s), stats); if (!f) continue;
      let part = g.split.find(x => x.key === `${o.key}:${f.key}`); if (!part) g.split.push(part = {key: `${o.key}:${f.key}`, label: f.label, help: f.help, color: o.color, shots: [], energy: 0, own: 0}); part.shots.push(s); part.energy += s[S.v]; part.own += f.own;
    }
    for (const g of groups.values()) g.split.sort((a, b) => b.shots.length - a.shots.length);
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
  function chronicle(shot, ctx) {
    const {stats, pm, decision, replay, name} = ctx, t0 = stats.started_at_unix_ms, o = outcome(shot, pm), launch = shot[S.launch], end = shot[S.end];
    const who = name(shot[S.player]), target = pm?.victim, victim = shot[S.victim], ended = shot[S.fin] != null;
    const near = o.key === 'hit' ? null : closest(replay, shot, t0, target), wrong = victim != null && target != null && victim !== target;
    const headline = o.key === 'hit' ? `${who} killed ${victim != null ? name(victim) : 'a player'}${wrong ? `, aiming at ${name(target)}` : ''}`
      : target != null ? `${who} missed ${name(target)}` : `${who}: ${o.label}`;
    const steps = [], step = (t, text, cls) => steps.push({t, text, cls});
    if (decision && pm) {
      const c = decision.choice || {}, alts = Array.isArray(pm.alternatives) ? pm.alternatives : [], rank = alts.findIndex(a => a.velocity === c.velocity && a.angle_degrees === c.angle_degrees);
      const plan = target != null ? `aimed at ${name(target)}${num(pm.flight_ticks) ? `, expecting a hit after ${fix(pm.flight_ticks / 60)} s` : ''}` : `fired without a predicted hit (${String(pm.reason || 'no reason recorded').toLowerCase()})`;
      step(decision.timestamp_unix_ms - t0, `Decided: ${plan}${rank >= 0 && alts.length > 1 ? `. Choice ${rank + 1} of the ${alts.length} best` : ''}${pm.own_doom >= .25 ? `. It gave itself a ${pct(pm.own_doom)} chance of dying within 1.5 s, so it stopped saving energy` : ''}`);
    }
    step(launch, `Launched at speed ${fix(shot[S.v], 0)}, ${fix(shot[S.angle], 0)}°${num(shot[S.energy]) ? `. Energy ${fix(shot[S.energy], 0)} → ${fix(Math.max(0, shot[S.energy] - shot[S.v]), 0)}` : ''}`);
    if (pm?.part_index != null && end != null && shot[S.samples] > 1 && pm.part_index < shot[S.samples]) step(launch + (end - launch) * pm.part_index / (shot[S.samples] - 1), 'Left the path the bot had predicted', 'bad');
    if (near) step(launch + near.f * (end - launch), near.distance <= 5 ? `Passed through the place ${name(target)} had stood` : `Closest to where ${name(target)} stood: ${fix(near.distance, near.distance < 20 ? 1 : 0)} units (a hit needs about 4)`);
    let gone = false; // only the target's first death matters to this shot
    const fate = foresight(shot, pm, stats), fatal = fatalKill(shot, o.key, pm, stats);
    for (const k of stats.kills) {
      if (k[0] < launch || k[0] > (end ?? launch) || k[4] === shot[S.fin]) continue;
      const by = k[1] === k[2] ? 'itself' : `${name(k[1])}${k[3] ? ' (debris)' : ''}`;
      if (k[2] === target) { if (!gone) step(k[0], `${name(target)} was killed by ${by} and respawned elsewhere`, 'bad'); gone = true; }
      else if (k[2] === shot[S.player] && k !== fatal) step(k[0], `${who} was killed by ${by}; this shot kept its slot`);
    }
    if (o.key === 'died' && fatal) step(fatal[0], `${who} was killed by ${fatal[1] === fatal[2] ? 'itself' : name(fatal[1])}${fatal[3] ? ' (debris)' : ''}, and the debris took this shot's slot`, 'bad');
    if (fate && fate.kill[5] >= launch) step(fate.kill[5], `The fatal shot was launched by ${name(fate.kill[1])}`);
    if (end != null) step(end, ended ? ({0: `Hit ${victim != null ? name(victim) : 'a player'}`, 1: 'Hit the shooter', 2: 'Ended on a planet or inside the field', 3: 'Left the field', 4: 'Stopped at the 2000-tick limit'})[shot[S.fate]] : `Gone: ${o.label}. The server never reports such a path`, o.key === 'hit' ? 'good' : '');
    steps.sort((a, b) => a.t - b.t);
    return {o, headline, steps, fate, fatal};
  }
  function story(shot, ctx) {
    const {o, headline, steps, fate} = chronicle(shot, ctx), {name, seek} = ctx, launch = shot[S.launch];
    return el('div', {className: 'story'},
      el('div', {className: 'storyhead'}, el('i', {className: 'dot', style: `background:${o.color}`}), el('b', {}, headline)),
      o.key === 'hit' ? null : el('p', {}, el('b', {}, `${o.label[0].toUpperCase()}${o.label.slice(1)}. `), o.help),
      fate ? el('p', {}, el('b', {}, `${fate.label[0].toUpperCase()}${fate.label.slice(1)}. `), fate.help, fate.chance != null ? ` It put the chance at ${pct(fate.chance)}.` : '', fate.own ? ` The killer, ${name(fate.kill[1])}, is one of our bots.` : '') : null,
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
const row = (g, cls) => el('div', {className: `orow${cls}${picked === g.key ? ' picked' : ''}`, title: `${g.help}\n${g.shots.length} of ${total} shots, ${fix(g.energy, 0)} energy${g.own ? `; ${g.own} by our own bots` : ''}. Click to step through them.`, onclick: () => onPick(g.key, g)},
      el('span', {className: 'olabel'}, cls ? null : el('i', {className: 'dot', style: `background:${g.color}`}), g.label), el('span', {className: 'obar'}, el('i', {style: `width:${100 * g.shots.length / most}%;background:${g.color}`})), el('b', {}, pct(g.shots.length / total)), el('span', {className: 'ocount'}, String(g.shots.length)));
    return el('div', {className: 'outcomes'}, ...groups.flatMap(g => [row(g, ''), ...g.split.map(x => row(x, ' sub'))]));
  }

  // ---- What a bot did between shots: [from, to, phase] over the game, from its recorded decisions ----
  const PHASES = {
    low_energy: ['saving energy', '#3d6fa8', 'Too little energy: for any shot, or for one without a predicted hit.'],
    all_hits_doomed: ['every target already dying', '#c9973a', 'Every hit it could make was on a player that a shot in flight would probably kill first.'],
    own_hit_pending: ['own shots will do it', '#7a5fb0', 'One of its own shots in flight was already predicted to hit each remaining target.'],
    firing: ['choosing and launching', '#7de3a1', 'From the state of the game a decision was based on to its launch: the search, then the wait for its energy and launch step.'],
    between: ['between decisions', '#55657a', 'From a launch to the state of the game the next decision was based on.'],
    dropped: ['chosen shot not fired', '#ff7a2f', 'A shot was chosen, but no matching launch followed before the next decision.'],
    other: ['other wait', '#8799af', 'Any other recorded reason, for example no known target.'],
  };
  function phases(stats, rows, player) {
    const t0 = stats.started_at_unix_ms, stop = stats.end_card_ms ?? stats.duration_ms, launch = new Map(stats.shots.map(x => [x[S.begin], x[S.launch]])), out = [];
    const mine = rows.filter(r => r.player === player && r.decided_ms != null), add = (a, b, k) => { a = Math.max(0, a); b = Math.min(b, stop); if (b > a) { const last = out.at(-1); if (last && last[2] === k && last[1] === a) last[1] = b; else out.push([a, b, k]); } };
    mine.forEach((r, i) => {
      const from = r.decided_ms - t0, to = i + 1 < mine.length ? mine[i + 1].decided_ms - t0 : stop;
      if (r.class === 'wait') return add(from, to, PHASES[r.wait_reason] ? r.wait_reason : r.wait_reason === 'no_hit_low_energy' ? 'low_energy' : 'other');
      const at = launch.get(r.begin_sequence); if (at == null || at > to) return add(from, to, 'dropped');
      add(from, at, 'firing'); add(Math.max(from, at), to, 'between');
    });
    return out;
  }

  // What to look at when a shot is replayed, by its outcome.
  const LOOK = {
    hit: 'Follow the bold path into the target.', target_gone: 'Watch the target: it is killed before the shot arrives.', died: 'Watch the shooter: a new shot survives its first death, the second one removes it.',
    map_missing: 'Watch where the bold path leaves the dashed prediction: an unknown planet bends it there.', map_off: 'Watch where the bold path leaves the dashed prediction, near a misplaced planet.', map_small: 'Watch the bold path drift away from the dashed prediction.',
    early: 'The bot barely knew this map: compare the bold path with the dashed prediction.', miss: 'Watch how the bold path passes the place where the target stood.', timing: 'Compare the bold path with the dashed prediction.', evicted: 'The shot vanishes when its shooter fires a 16th newer one.',
  };
  // The kills, deaths and shot ends of one player in [from, to], as captions.
  function happenings(stats, id, from, to, pmOf, name) {
    const out = [], who = name(id), within = t => t >= from && t <= to;
    for (const k of stats.kills) if (within(k[0])) { if (k[2] === id) out.push({t: k[0], text: `${who} is killed by ${k[1] === id ? 'itself' : name(k[1])}`, cls: 'bad', fin: k[4]}); else if (k[1] === id) out.push({t: k[0], text: `${who} kills ${name(k[2])}`, cls: 'good', fin: k[4]}); }
    for (const x of stats.shots) if (x[S.player] === id && x[S.fate] !== 0 && x[S.end] != null && within(x[S.end])) out.push({t: x[S.end], text: `${who}'s shot: ${outcome(x, pmOf(x)).label}`});
    return out.sort((a, b) => a.t - b.t);
  }

  // ---- About ten moments worth watching: [{t, to, title, detail, shot, player}] in game order ----
  function moments(stats, ids, pmOf, name) {
    const stop = stats.end_card_ms ?? stats.duration_ms, out = [], used = new Set(), secs = ms => `${fix(ms / 1000, 0)} s`;
    const times = n => `${n} time${n === 1 ? '' : 's'}`, lives = [...ids].sort((a, b) => a - b).map(id => ({id, kills: stats.kills.filter(k => k[1] === id && k[2] !== id && k[0] <= stop).map(k => k[0]), deaths: stats.kills.filter(k => k[2] === id && k[0] <= stop).map(k => k[0]), shots: stats.shots.filter(x => x[S.player] === id && x[S.launch] < stop)})).filter(p => p.shots.length);
    // The best candidate of each bot, then the best `n` of those: one bad bot does not fill the list.
    const best = (find, score, n) => lives.map(find).filter(Boolean).sort((a, b) => score(b) - score(a)).slice(0, n), widest = list => list.reduce((a, b) => !a || b.to - b.t > a.to - a.t ? b : a, null);
    const gaps = marks => marks.slice(1).map((to, i) => ({t: marks[i], to}));
    for (const g of best(p => { const w = widest(gaps([0, ...p.kills, stop])); return w && w.to - w.t >= 8000 && {...w, p}; }, g => g.to - g.t, 2)) {
      const fired = g.p.shots.filter(x => x[S.launch] >= g.t && x[S.launch] < g.to), top = breakdown(fired, pmOf, stats).filter(x => x.key !== 'hit')[0];
      out.push({...g, player: g.p.id, title: `${name(g.p.id)}: ${secs(g.to - g.t)} without a kill`, detail: `${fired.length} shot${fired.length === 1 ? '' : 's'}${top ? `, mostly “${top.label}”` : ''}; died ${times(g.p.deaths.filter(d => d > g.t && d <= g.to).length)}`, look: `Watch where ${name(g.p.id)}'s shots end.`});
    }
    const run = (marks, breaks) => { let top = null, now = []; for (const [t, isBreak] of [...marks.map(t => [t, 0]), ...breaks.map(t => [t, 1])].sort((a, b) => a[0] - b[0])) { if (isBreak) now = []; else { now.push(t); if (!top || now.length > top.n) top = {t: now[0], to: t, n: now.length}; } } return top; };
    for (const g of best(p => { const w = run(p.deaths, p.kills); return w?.n >= 3 && {...w, p}; }, g => g.n, 2)) out.push({...g, player: g.p.id, title: `${name(g.p.id)}: died ${g.n} times without a kill`, detail: `within ${secs(g.to - g.t)}`, look: `Watch who hits ${name(g.p.id)}, and from where.`});
    for (const g of best(p => { const w = run(p.kills, p.deaths); return w?.n >= 3 && {...w, p}; }, g => g.n, 1)) out.push({...g, player: g.p.id, title: `${name(g.p.id)}: ${g.n} kills in one life`, detail: `within ${secs(g.to - g.t)}`, look: `Watch ${name(g.p.id)}'s shots land.`});
    for (const g of best(p => { const w = widest(gaps([...p.shots.map(x => x[S.launch]), stop])); return w && w.to - w.t >= 5000 && {...w, p}; }, g => g.to - g.t, 1)) out.push({...g, player: g.p.id, title: `${name(g.p.id)}: ${secs(g.to - g.t)} without firing`, detail: 'the longest pause of the game', look: `Watch the “doing” row: why does ${name(g.p.id)} wait?`});
    const missed = lives.flatMap(p => p.shots).filter(x => x[S.fate] !== 0 && x[S.fate] < 7).sort((a, b) => b[S.v] - a[S.v]);
    const shot = (list, title) => { for (const x of list) { used.add(x); const pm = pmOf(x); out.push({t: x[S.launch], to: x[S.end], shot: x, title: `${name(x[S.player])}: ${title}`, look: LOOK[outcome(x, pm).key], detail: `${fix(x[S.v], 0)} energy${pm?.victim != null ? ` at ${name(pm.victim)}` : ''}: ${outcome(x, pm).label}`}); } };
    shot(missed.filter(x => foresight(x, pmOf(x), stats)?.key === 'missed').slice(0, 1), 'a death it did not foresee');
    shot(missed.filter(x => !used.has(x)).slice(0, 3), 'an expensive miss');
    return out.sort((a, b) => a.t - b.t);
  }
  const momentList = (list, clock, onPick, picked) => list.length ? el('div', {className: 'moments'}, ...list.map(m => el('div', {className: `moment${m === picked ? ' picked' : ''}`, title: 'Go to this moment', onclick: () => onPick(m)}, el('span', {className: 'when'}, clock(m.t)), el('span', {}, el('b', {}, m.title), el('small', {}, m.detail))))) : el('div', {className: 'note'}, 'Nothing stands out in this game.');

  // ---- What shots brought by how long they were planned to fly (aimed shots that could finish): one row per band ----
  function yields(list, pmOf) {
    const rows = [[0, 50], [50, 75], [75, 100], [100, 150], [150, Infinity]].map(([lo, hi]) => ({lo, hi, shots: 0, energy: 0, hit: 0, died: 0, target_gone: 0}));
    for (const s of list) { const pm = pmOf(s); if (pm?.victim == null || !num(pm.flight_ticks) || s[S.fate] >= 7) continue; const r = rows.find(r => pm.flight_ticks < r.hi), k = outcome(s, pm).key; r.shots++; r.energy += s[S.v]; if (k in r) r[k]++; }
    return rows.filter(r => r.shots);
  }
  window.shots = {chronicle, LOOK, happenings, FORESIGHT, foresight, PHASES, phases, moments, momentList, yields, S, OUT, OUTCOMES, outcome, breakdown, loadReplay, positionAt, lastAt, closest, story, rollingAccuracy, rollingRate, rollingEnergy, spark, outcomeTable, el, fix, pct};
})();
