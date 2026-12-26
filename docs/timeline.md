---
hide:
  - navigation
  - toc
---

# Performance Timeline

Interactive metrics across Einsteinbot's development history (`dcc3629` on 2026-11-26 → `31f7473` on 2026-12-26). Click any point to inspect its metrics and open the GitHub commit or diff since the previous milestone.

<div id="ein-timeline-root" class="ein-tl">
  <div id="ein-tl-banner" class="ein-tl-banner"></div>

  <div class="ein-tl-toolbar">
    <div class="ein-tl-controls">
      <button id="toggleCI" class="ein-chip active" type="button">95% CI bands</button>
      <button id="toggleScatter" class="ein-chip" type="button">Per-match dots</button>
      <button id="toggleRefs" class="ein-chip active" type="button">Anchor / Gravitoast refs</button>
      <button id="toggleDrops" class="ein-chip active" type="button">Highlight drops</button>
    </div>
    <label class="ein-chip" title="Load local timeline.json or relative.json">
      Load JSON…
      <input id="einFileInput" type="file" accept=".json" multiple hidden />
    </label>
  </div>

  <section class="ein-inspector">
    <div class="ein-inspector-head">
      <div>
        <strong id="insTitle">Select a milestone</strong>
        <span id="insBadge" class="ein-badge baseline">baseline</span>
      </div>
      <div id="insLinks" class="ein-inspector-links"></div>
    </div>
    <p id="insDesc" class="ein-inspector-desc"></p>
    <div id="insStats" class="ein-stat-grid"></div>
  </section>

  <section class="ein-card">
    <div class="ein-card-head">
      <h3>Points &amp; Kills per Minute (Fixed Yardstick)</h3>
      <div class="ein-tl-controls" id="scoringMode">
        <button class="ein-chip active" data-mode="headline" type="button">Points &amp; Kills</button>
        <button class="ein-chip" data-mode="phases" type="button">@0–20s vs @20–60s</button>
        <button class="ein-chip" data-mode="victims" type="button">Active vs Dummy kills</button>
      </div>
    </div>
    <div id="chartScoring" class="ein-plot"></div>
  </section>

  <div class="ein-grid-2">
    <section class="ein-card">
      <div class="ein-card-head">
        <h3>Shot Efficiency &amp; Energy</h3>
        <div class="ein-tl-controls" id="effMode">
          <button class="ein-chip active" data-mode="energy" type="button">k/100e &amp; e/shot</button>
          <button class="ein-chip" data-mode="accuracy" type="button">k/shot &amp; lost %</button>
          <button class="ein-chip" data-mode="rate" type="button">shots/m &amp; deaths/m</button>
        </div>
      </div>
      <div id="chartEff" class="ein-plot short"></div>
    </section>

    <section class="ein-card">
      <div class="ein-card-head">
        <h3>Compute &amp; Efficiency</h3>
        <span class="ein-hint">user + sys CPU s / 60 s game (3 cores / 6 threads)</span>
      </div>
      <div id="chartCpu" class="ein-plot short"></div>
    </section>
  </div>

  <section class="ein-card">
    <div class="ein-card-head">
      <h3>Consecutive Head-to-Head Deltas (2× New vs 2× Old + 2× Dummy)</h3>
      <div class="ein-tl-controls" id="relMode">
        <button class="ein-chip active" data-metric="points_per_min" type="button">points/min Δ</button>
        <button class="ein-chip" data-metric="kills_per_min" type="button">kills/min Δ</button>
        <button class="ein-chip" data-metric="kills_per_100e" type="button">kills/100e Δ</button>
        <button class="ein-chip" data-metric="cpu_s" type="button">CPU s Δ</button>
      </div>
    </div>
    <div id="chartRel" class="ein-plot short"></div>
  </section>
</div>
