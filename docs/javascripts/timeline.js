(() => {
  const REPO_URL = "https://github.com/fkarg/Einsteinbot";
  const PLOTLY_CDN = "https://cdn.plot.ly/plotly-2.35.2.min.js";

  const PILOT_FALLBACK = {
    preview: true,
    milestones: [
      {
        index: 1, commit: "dcc3629", date: "2026-11-26", kind: "baseline",
        label: "v2 K<=1", annotation: "Estimator v2: K<=1 evidence-based physical-planet model",
        matches_scored: 6,
        bots: {
          Cand: {
            points_per_min: { mean: 0.0, ci95: 0.0, values: [0, 0, 0, 0, 0, 0] },
            kills_per_min: { mean: 0.0, ci95: 0.0, values: [0, 0, 0, 0, 0, 0] },
            dummy_kills_per_min: { mean: 0.0, ci95: 0.0, values: [0, 0, 0, 0, 0, 0] },
            real_kills_per_min: { mean: 0.0, ci95: 0.0, values: [0, 0, 0, 0, 0, 0] },
            shots_per_min: { mean: 13.0, ci95: null, values: [] },
            kills_per_shot: { mean: 0.0, ci95: null, values: [] },
          },
        },
      },
      {
        index: 2, commit: "abfa6e2", date: "2026-11-26", kind: "jump",
        label: "Field-fit K>=2", annotation: "Field-comparison estimator along paths, grows K>=2",
        matches_scored: 6,
        bots: {
          Cand: {
            points_per_min: { mean: 0.8, ci95: 0.8, values: [] },
            kills_per_min: { mean: 0.8, ci95: 0.8, values: [] },
            dummy_kills_per_min: { mean: 0.5, ci95: null, values: [] },
            real_kills_per_min: { mean: 0.3, ci95: null, values: [] },
            shots_per_min: { mean: 12.0, ci95: null, values: [] },
            kills_per_shot: { mean: 0.067, ci95: null, values: [] },
          },
        },
      },
      {
        index: 3, commit: "19703c7", date: "2026-11-27", kind: "jump",
        label: "Cascade/B* (p11)", annotation: "Production cascade / B* / resumable estimator search (p11)",
        matches_scored: 6,
        bots: {
          Cand: {
            points_per_min: { mean: 1.3, ci95: 0.5, values: [] },
            kills_per_min: { mean: 1.3, ci95: 0.5, values: [] },
            dummy_kills_per_min: { mean: 0.7, ci95: null, values: [] },
            real_kills_per_min: { mean: 0.6, ci95: null, values: [] },
            shots_per_min: { mean: 22.0, ci95: null, values: [] },
            kills_per_shot: { mean: 0.059, ci95: null, values: [] },
          },
        },
      },
    ],
  };

  let plotlyPromise = null;
  function loadPlotly() {
    if (window.Plotly) return Promise.resolve(window.Plotly);
    if (!plotlyPromise) {
      plotlyPromise = new Promise((resolve, reject) => {
        const s = document.createElement("script");
        s.src = PLOTLY_CDN;
        s.onload = () => resolve(window.Plotly);
        s.onerror = reject;
        document.head.appendChild(s);
      });
    }
    return plotlyPromise;
  }

  function isDarkScheme() {
    return document.body.getAttribute("data-md-color-scheme") === "slate";
  }

  function themePalette() {
    const dark = isDarkScheme();
    return dark
      ? {
          plotBg: "#0d1117",
          grid: "#21262d",
          zero: "#30363d",
          text: "#e6edf3",
          muted: "#8b949e",
          hoverBg: "#161b22",
          hoverBorder: "#30363d",
        }
      : {
          plotBg: "#ffffff",
          grid: "#e5e7eb",
          zero: "#cbd5e1",
          text: "#1f2328",
          muted: "#656d76",
          hoverBg: "#f6f8fa",
          hoverBorder: "#d0d7de",
        };
  }

  async function tryFetch(paths) {
    for (const p of paths) {
      try {
        const r = await fetch(p, { cache: "no-store" });
        if (r.ok) return await r.json();
      } catch (_) {}
    }
    return null;
  }

  function statOf(m, bot, metric) {
    return m?.bots?.[bot]?.[metric] || {};
  }

  function fmt(v, d = 2) {
    return v === null || v === undefined || Number.isNaN(v) ? "—" : Number(v).toFixed(d);
  }

  async function mountTimeline(root) {
    if (root.dataset.mounted === "1") return;
    root.dataset.mounted = "1";

    const Plotly = await loadPlotly();
    const STATE = {
      timeline: null,
      relative: null,
      showCI: true,
      showScatter: false,
      showRefs: true,
      showDrops: true,
      scoringMode: "headline",
      effMode: "energy",
      relMetric: "points_per_min",
      selectedIdx: 0,
    };

    const $ = (id) => root.querySelector(`#${id}`);

    const PLOT_CONFIG = {
      responsive: true,
      displaylogo: false,
      modeBarButtonsToRemove: ["select2d", "lasso2d", "autoScale2d"],
    };

    function baseLayout(yTitle, extra = {}) {
      const p = themePalette();
      return {
        paper_bgcolor: "rgba(0,0,0,0)",
        plot_bgcolor: p.plotBg,
        font: { color: p.text, size: 12 },
        margin: { l: 54, r: 54, t: 34, b: 92 },
        hovermode: "x unified",
        hoverlabel: {
          bgcolor: p.hoverBg,
          bordercolor: p.hoverBorder,
          font: { color: p.text, size: 12 },
        },
        legend: { orientation: "h", y: 1.15, x: 0, bgcolor: "rgba(0,0,0,0)" },
        xaxis: { gridcolor: p.grid, tickangle: -38, automargin: true, type: "category" },
        yaxis: { title: yTitle, gridcolor: p.grid, zerolinecolor: p.zero },
        ...extra,
      };
    }

    function dropShapes(ms) {
      if (!STATE.showDrops) return [];
      return ms
        .map((m, i) =>
          m.kind === "drop"
            ? {
                type: "rect",
                xref: "x",
                yref: "paper",
                x0: i - 0.38,
                x1: i + 0.38,
                y0: 0,
                y1: 1,
                fillcolor: "rgba(248,81,73,0.12)",
                line: { color: "rgba(248,81,73,0.45)", width: 1, dash: "dot" },
                layer: "below",
              }
            : null
        )
        .filter(Boolean);
    }

    function ciBandTraces(x, ms, bot, metric, color, fillRgba, name, yaxis = "y") {
      const y = ms.map((m) => statOf(m, bot, metric).mean ?? null);
      const ci = ms.map((m) => statOf(m, bot, metric).ci95 ?? 0);
      const traces = [];
      if (STATE.showCI) {
        const hi = y.map((v, i) => (v === null ? null : v + (ci[i] || 0)));
        const lo = y.map((v, i) => (v === null ? null : v - (ci[i] || 0)));
        traces.push({
          x: [...x, ...x.slice().reverse()],
          y: [...hi, ...lo.slice().reverse()],
          fill: "toself",
          fillcolor: fillRgba,
          line: { width: 0 },
          hoverinfo: "skip",
          showlegend: false,
          yaxis,
        });
      }
      traces.push({
        x,
        y,
        name,
        mode: "lines+markers",
        line: { color, width: 2.3 },
        marker: {
          size: ms.map((m) => (m.kind === "drop" ? 9 : 6)),
          symbol: ms.map((m) => (m.kind === "drop" ? "triangle-down" : "circle")),
          color: ms.map((m) => (m.kind === "drop" && STATE.showDrops ? "#f85149" : color)),
        },
        customdata: ms.map((_, i) => i),
        yaxis,
      });
      if (STATE.showScatter) {
        const sx = [], sy = [];
        ms.forEach((m, i) => {
          (statOf(m, bot, metric).values || []).forEach((v) => {
            if (v !== null && v !== undefined) {
              sx.push(x[i]);
              sy.push(v);
            }
          });
        });
        if (sx.length) {
          traces.push({
            x: sx,
            y: sy,
            mode: "markers",
            marker: { color, size: 4, opacity: 0.45 },
            showlegend: false,
            hoverinfo: "skip",
            yaxis,
          });
        }
      }
      return traces;
    }

    function refTrace(x, ms, bot, metric, color, label) {
      const vals = ms.map((m) => statOf(m, bot, metric).mean ?? null);
      if (!vals.some((v) => v !== null)) return [];
      return [
        {
          x,
          y: vals,
          name: label,
          mode: "lines",
          line: { color, width: 1.5, dash: "dash" },
          opacity: 0.75,
        },
      ];
    }

    function renderInspector(idx) {
      const ms = STATE.timeline?.milestones || [];
      if (!ms.length) return;
      idx = Math.max(0, Math.min(idx, ms.length - 1));
      STATE.selectedIdx = idx;
      const m = ms[idx];
      const prev = idx > 0 ? ms[idx - 1] : null;
      $("insTitle").innerHTML =
        `#${m.index} <code>${m.commit}</code> — ${m.label} <span class="ein-hint">(${m.date})</span>`;
      const badge = $("insBadge");
      badge.textContent = m.kind || "milestone";
      badge.className = `ein-badge ${m.kind || "baseline"}`;
      $("insDesc").textContent = m.annotation || "";

      const links = [
        `<a href="${REPO_URL}/commit/${m.commit}" target="_blank" rel="noopener">Commit ${m.commit} ↗</a>`,
      ];
      if (prev) {
        links.push(
          `<a href="${REPO_URL}/compare/${prev.commit}...${m.commit}" target="_blank" rel="noopener">Diff ${prev.commit}…${m.commit} ↗</a>`
        );
      }
      $("insLinks").innerHTML = links.join("");

      const fields = [
        ["points/min", "points_per_min", 1],
        ["kills/min", "kills_per_min", 1],
        ["@0–20s k/m", "kills_0_20", 1],
        ["@20–60s k/m", "kills_20_60", 1],
        ["real k/m", "real_kills_per_min", 1],
        ["dummy k/m", "dummy_kills_per_min", 1],
        ["deaths/min", "deaths_per_min", 1],
        ["shots/min", "shots_per_min", 1],
        ["kills/shot", "kills_per_shot", 3],
        ["energy/shot", "energy_per_shot", 2],
        ["kills/100e", "kills_per_100e", 2],
        ["lost %", "lost_pct", 1],
        ["CPU / game", "cpu_s", 1],
      ];
      $("insStats").innerHTML = fields
        .map(([label, key, d]) => {
          const s = statOf(m, "Cand", key);
          const ci =
            s.ci95 !== null && s.ci95 !== undefined
              ? ` <span class="ein-hint">±${fmt(s.ci95, d)}</span>`
              : "";
          return `<div class="ein-stat"><div class="k">${label}</div><div class="v">${fmt(s.mean, d)}${ci}</div></div>`;
        })
        .join("");
    }

    function wireClick(el) {
      el.removeAllListeners?.("plotly_click");
      el.on("plotly_click", (ev) => {
        const pt = ev.points?.[0];
        if (pt && typeof pt.customdata === "number") renderInspector(pt.customdata);
      });
    }

    function renderAll() {
      const ms = STATE.timeline?.milestones || [];
      const x = ms.map((m) => `${m.index}. ${m.commit}`);
      const shapes = dropShapes(ms);
      const p = themePalette();

      // 1. Scoring
      const traces1 = [];
      if (STATE.scoringMode === "headline") {
        traces1.push(...ciBandTraces(x, ms, "Cand", "points_per_min", "#58a6ff", "rgba(88,166,255,0.16)", "points/min"));
        traces1.push(...ciBandTraces(x, ms, "Cand", "kills_per_min", "#3fb950", "rgba(63,185,80,0.14)", "kills/min"));
        if (STATE.showRefs) {
          traces1.push(...refTrace(x, ms, "Anchor", "points_per_min", "#bc8cff", "Anchor pts/m"));
          traces1.push(...refTrace(x, ms, "Gravitoast", "points_per_min", "#d29922", "Gravitoast pts/m"));
        }
      } else if (STATE.scoringMode === "phases") {
        traces1.push(...ciBandTraces(x, ms, "Cand", "kills_0_20", "#d29922", "rgba(210,153,34,0.15)", "@0–20s k/m"));
        traces1.push(...ciBandTraces(x, ms, "Cand", "kills_20_60", "#3fb950", "rgba(63,185,80,0.15)", "@20–60s k/m"));
      } else {
        traces1.push(...ciBandTraces(x, ms, "Cand", "real_kills_per_min", "#58a6ff", "rgba(88,166,255,0.15)", "Active-bot k/m"));
        traces1.push(...ciBandTraces(x, ms, "Cand", "dummy_kills_per_min", "#8b949e", "rgba(139,148,158,0.15)", "Dummy k/m"));
      }
      const el1 = $("chartScoring");
      Plotly.newPlot(el1, traces1, baseLayout("Per minute", { shapes }), PLOT_CONFIG);
      wireClick(el1);

      // 2. Efficiency
      const traces2 = [];
      let layout2;
      if (STATE.effMode === "energy") {
        traces2.push(...ciBandTraces(x, ms, "Cand", "kills_per_100e", "#3fb950", "rgba(63,185,80,0.14)", "kills/100e", "y"));
        traces2.push(...ciBandTraces(x, ms, "Cand", "energy_per_shot", "#d29922", "rgba(210,153,34,0.14)", "energy/shot", "y2"));
        layout2 = baseLayout("kills / 100e", {
          shapes,
          yaxis2: { title: "energy / shot", overlaying: "y", side: "right", showgrid: false },
        });
      } else if (STATE.effMode === "accuracy") {
        traces2.push(...ciBandTraces(x, ms, "Cand", "kills_per_shot", "#58a6ff", "rgba(88,166,255,0.14)", "kills/shot", "y"));
        traces2.push(...ciBandTraces(x, ms, "Cand", "lost_pct", "#f85149", "rgba(248,81,73,0.14)", "lost % (evicted)", "y2"));
        layout2 = baseLayout("kills / shot", {
          shapes,
          yaxis2: { title: "lost %", overlaying: "y", side: "right", showgrid: false },
        });
      } else {
        traces2.push(...ciBandTraces(x, ms, "Cand", "shots_per_min", "#58a6ff", "rgba(88,166,255,0.14)", "shots/min"));
        traces2.push(...ciBandTraces(x, ms, "Cand", "deaths_per_min", "#f85149", "rgba(248,81,73,0.14)", "deaths/min"));
        layout2 = baseLayout("Per minute", { shapes });
      }
      const el2 = $("chartEff");
      Plotly.newPlot(el2, traces2, layout2, PLOT_CONFIG);
      wireClick(el2);

      // 3. Compute
      const ptsPerCpu = ms.map((m) => {
        const pt = statOf(m, "Cand", "points_per_min").mean;
        const c = statOf(m, "Cand", "cpu_s").mean;
        return pt != null && c != null && c > 0 ? pt / (c / 60) : null;
      });
      const traces3 = [
        ...ciBandTraces(x, ms, "Cand", "cpu_s", "#bc8cff", "rgba(188,140,255,0.16)", "CPU s / game", "y"),
        {
          x,
          y: ptsPerCpu,
          name: "points / CPU-min",
          mode: "lines+markers",
          line: { color: "#3fb950", width: 2, dash: "dot" },
          marker: { size: 5 },
          customdata: ms.map((_, i) => i),
          yaxis: "y2",
        },
      ];
      const el3 = $("chartCpu");
      Plotly.newPlot(
        el3,
        traces3,
        baseLayout("CPU seconds", {
          shapes,
          yaxis2: { title: "pts / CPU-min", overlaying: "y", side: "right", showgrid: false },
        }),
        PLOT_CONFIG
      );
      wireClick(el3);

      // 4. Relative consecutive deltas
      const pairs = STATE.relative?.pairs || [];
      const el4 = $("chartRel");
      if (!pairs.length) {
        Plotly.newPlot(
          el4,
          [],
          baseLayout("New − Old", {
            annotations: [
              {
                text: "Waiting for Run 12 relative.json (all 27 consecutive pairs)",
                xref: "paper",
                yref: "paper",
                x: 0.5,
                y: 0.5,
                showarrow: false,
                font: { color: p.muted, size: 14 },
              },
            ],
          }),
          PLOT_CONFIG
        );
      } else {
        const rx = pairs.map((pr) => `${pr.old.commit}→${pr.new.commit}`);
        const ry = pairs.map((pr) => pr.metrics?.[STATE.relMetric]?.diff_mean ?? 0);
        const rci = pairs.map((pr) => pr.metrics?.[STATE.relMetric]?.diff_ci95 ?? 0);
        const invertGood = STATE.relMetric === "cpu_s";
        const colors = ry.map((v) => ((invertGood ? v <= 0 : v >= 0) ? "#3fb950" : "#f85149"));
        Plotly.newPlot(
          el4,
          [
            {
              x: rx,
              y: ry,
              type: "bar",
              marker: { color: colors },
              error_y: { type: "data", array: rci, visible: STATE.showCI, color: p.muted },
              customdata: pairs.map((pr) => `${REPO_URL}/compare/${pr.old.commit}...${pr.new.commit}`),
            },
          ],
          baseLayout(`New − Old (${STATE.relMetric})`),
          PLOT_CONFIG
        );
        el4.removeAllListeners?.("plotly_click");
        el4.on("plotly_click", (ev) => {
          const url = ev.points?.[0]?.customdata;
          if (url) window.open(url, "_blank", "noopener");
        });
      }

      renderInspector(STATE.selectedIdx);
    }

    const wireToggle = (id, key) => {
      const el = $(id);
      el.addEventListener("click", () => {
        STATE[key] = !STATE[key];
        el.classList.toggle("active", STATE[key]);
        renderAll();
      });
    };
    wireToggle("toggleCI", "showCI");
    wireToggle("toggleScatter", "showScatter");
    wireToggle("toggleRefs", "showRefs");
    wireToggle("toggleDrops", "showDrops");

    const wireGroup = (containerId, attr, stateKey) => {
      const box = $(containerId);
      box.querySelectorAll("button").forEach((btn) => {
        btn.addEventListener("click", () => {
          box.querySelectorAll("button").forEach((b) => b.classList.remove("active"));
          btn.classList.add("active");
          STATE[stateKey] = btn.dataset[attr];
          renderAll();
        });
      });
    };
    wireGroup("scoringMode", "mode", "scoringMode");
    wireGroup("effMode", "mode", "effMode");
    wireGroup("relMode", "metric", "relMetric");

    $("einFileInput").addEventListener("change", async (ev) => {
      for (const f of ev.target.files) {
        const parsed = JSON.parse(await f.text());
        if (parsed.milestones) STATE.timeline = parsed;
        if (parsed.pairs) STATE.relative = parsed;
      }
      $("ein-tl-banner").classList.remove("visible");
      renderAll();
    });

    // Re-theme Plotly charts automatically when Zensical's light/dark toggle is clicked.
    const observer = new MutationObserver(() => renderAll());
    observer.observe(document.body, { attributes: true, attributeFilter: ["data-md-color-scheme"] });

    const [tl, rel] = await Promise.all([
      tryFetch(["./data/timeline.json", "../timeline/data/timeline.json"]),
      tryFetch(["./data/relative.json", "../timeline/data/relative.json"]),
    ]);
    const banner = $("ein-tl-banner");
    if (tl) {
      STATE.timeline = tl;
    } else {
      STATE.timeline = PILOT_FALLBACK;
      banner.innerHTML =
        "Showing <strong>Run 10 pilot preview</strong> (3 commits). Once jolly finishes Run 11a and Run 12, commit <code>data/timeline/timeline.json</code> &amp; <code>data/timeline/relative.json</code> (or click <em>Load JSON…</em>).";
      banner.classList.add("visible");
    }
    STATE.relative = rel;
    STATE.selectedIdx = (STATE.timeline.milestones?.length || 1) - 1;
    renderAll();
  }

  function boot() {
    const root = document.getElementById("ein-timeline-root");
    if (root) mountTimeline(root);
  }

  if (typeof document$ !== "undefined" && document$.subscribe) {
    document$.subscribe(boot);
  } else {
    document.addEventListener("DOMContentLoaded", boot);
  }
})();
