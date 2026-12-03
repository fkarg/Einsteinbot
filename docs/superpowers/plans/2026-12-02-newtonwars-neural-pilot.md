# NewtonWars neural model pilot plan

**Goal** — Test a learned shot proposer and a learned gravity correction independently. Use the existing estimator as the baseline for both. Revisit a learned estimator once these pilots show which errors and costs are worth addressing.

**Architecture** — Rust exports causal decision snapshots and verifies launch controls with the existing simulator. The targeting model proposes several controls from the latest usable field. The residual model predicts a two-channel acceleration correction conditioned on a particular analytic planet estimate. Begin with fixed snapshots to isolate each model, then test both through changing beliefs and concurrent publications. See the [research and session checkpoint](../../brainstorms/2026-12-02-newtonwars-neural-models.md).

**Stack** — Rust `devtool`, plain NumPy tensor shards and JSON manifests, PyTorch on Mac CPU or MPS and Jolly CUDA. Use PyTorch predictions for the first offline comparison. Try ONNX export on the actual winning graph before adding Rust inference.

## 0. Verify the training environment and data path

- [x] Run a tiny convolution forward, backward, and optimizer step on Jolly. PyTorch `2.15.0+cu132` ran on the RTX 3070 and produced finite loss, gradients, and updated weights in FP32 and in BF16 and FP16 autocast. The FP16 check used gradient scaling.
- [ ] Store the first datasets as versioned tensors with manifests. Rust writes the inputs for both training and evaluation. Split by independent layout before exporting multiple snapshots from the same layout. Keep synthetic oracle inputs explicitly marked and capture truth for evaluation.
- [ ] For each pilot, overfit one batch and validate output units and coordinate conventions against Rust. Move the checkpoint between hosts and compare FP32 outputs within tolerance. Benchmark CUDA precision modes on the actual model and batch size before choosing a larger training budget.

## 1. Targeting pilot

**Hypothesis** — A small proposal model can find more usable shots within a fixed verification budget or fit the baseline's coverage into a smaller budget.

- [ ] Add an offline export and verification path to the [targeting evaluator](../../../src/bin/devtool/targeting.rs). Start with oracle maps. Freeze the field, launch and target positions, blockers, and available energy for each case. Turn off dynamic races for the first geometry fixture, then measure them in recorded decision contexts.
- [ ] Create two smoke layouts with ordinary, narrow-window, and blocked/no-shot cases. Use a high-budget offline search to find distinct verified angle windows across legal integer speeds. Compare that reference with the baseline at its working budget before training to see how much coverage is available to gain. Mask unsearched bins from the loss. Pin a fixture where a legal fractional shot hits even though the angle-bin centre misses.
- [ ] Fit a small CNN over the sampled field and target context with a heatmap head for legal speed and wrapped angle. Label bins by verified windows and use the existing solver for fractional refinement. Take a capped set of distinct peaks. Recheck serialized angle and speed with the existing simulator. Use the same verifier and candidate budget for the learned proposer, prepared Newton routes, and forward rays.
- [ ] As a starting budget, train on about 64 synthetic layouts with 16 validation layouts and 16 reserved test layouts. Generate roughly 16 varied target contexts per layout and time label generation on a few layouts before producing the full batch. The primary metric is verified hits within the same candidate budget, with misses counted at budget exhaustion. Report candidates to the first verified hit, setup and verification costs, model inference time, and energy cost. Score multiple useful routes and cases with no verified solution separately. Measure any end-to-end speed claim in the same Rust replay and on the same host after export.
- [ ] If the oracle test shows a speed or coverage gain, repeat on identical estimated fields and recorded decision-time beliefs with the same verifier. Assess truth-side hits and races where the capture supports them. This tests proposal quality without changing the estimator.

### First heuristic comparison

The offline `aim-pilot` command compares the default geometry search with a denser coarse angle grid (10° versus 2°). It changes refinement as well as coarse sampling, so either arm can find controls the other misses. It uses synthetic 24-planet oracle maps, frozen rosters, and a shared 179-tick search and verification horizon. It emits the layout, available energy, selected controls, verified victim and impact tick, and search-only timings. Run `cargo run --bin devtool -- aim-pilot 27261 12` for one layout. Add `10` to cap energy at 10.

Observed on the M4 in the dev profile with serial search and alternating arm order.

| Cases | Layouts | Default hits | Denser search hits |
| --- | --- | ---: | ---: |
| Generated energy | 27261–27264 | 47/48 | 47/48 |
| Energy capped at 10 | 27261–27264 | 36/48 | 40/48 |
| Energy capped at 10, follow-up layouts | 27265–27268 | 38/48 | 39/48 |

With generated energy, the denser search landed a median of 3 ticks earlier across common hits and spent a median of 2 more energy. It improved impact time or energy without worsening the other metric in four cases. Median search-only time was 102→385 ms with generated energy and 48→128 ms in the first capped batch. These timings describe this offline geometry workload. The capped batches add five hits across three independent layouts. Use constrained shots to test proposal quality and include the denser heuristic as a comparison. The first run used neither learned proposals nor live estimator updates or projectile races.

### First learned shot proposer

The [Rust exporter](../../../src/bin/devtool/aim_data.rs) samples a `32 × 18` field raster and simulates all 3,240 integer controls at energy 10 once per situation. The label includes the first opposing player hit and the impact tick. The [PyTorch trainer](../../../scripts/neural/targeting.py) adds shooter, intended target, and blocker channels and supplies continuous shooter and target positions to the head. Three strided convolutions feed a multi-label heatmap of integer speeds and headings relative to the direct bearing. The pilot uses no opponent in-flight forecasts, fractional controls, or live belief updates.

The initial dataset used six situations per layout, with three intended targets per situation. Train on layouts 27301–27324, select the checkpoint on 27325–27332, and evaluate on 27333–27340. Both runs used seed 0, batch size 32, and 25 epochs. The first one-example check reduced training loss from 0.81 to 0.29 and placed a verified hit within eight proposals.

| Test proposer | Hits within 8 checks | Hits within 32 checks |
| --- | ---: | ---: |
| Direct bearing | 3 | 11 |
| Mac FP32 network | 5 | 15 |
| Mac network interleaved with bearing | 4 | 11 |
| Jolly BF16 network | 4 | 15 |
| Jolly network interleaved with bearing | 5 | 13 |

These are intended-target counts across 144 targets on eight independent layouts. The integer lattice can hit 87 targets within 179 ticks. Layout 27335 contributed four extra hits for the Mac model and three for the Jolly model out of four net extra hits each. The reported outcomes use exact simulator labels for the proposed controls. The bearing baseline is a cheap check, and the same-budget comparison against Einsteinbot's prepared or denser search is still open. Keep these layouts as a pilot reference and choose fresh reserved layouts before tuning another model. The first smoke runs scored both splits for diagnosis. The current trainer loads only train and validation during fitting, then evaluates a frozen checkpoint on test only when requested. The checkpoint records the split, shard hashes, and training settings. The BF16-trained Jolly checkpoint loaded on the Mac and reproduced the same hit counts at 32 checks.

To reproduce the dataset and run on the Mac, use an environment with PyTorch 2.15 and NumPy 2.5.4. On Jolly, enter the existing training shell and pass `--device cuda --precision bf16` to the training command.

```sh
data=$(mktemp -d)
mkdir "$data/train" "$data/validation" "$data/test"
cargo build --locked --offline --bin devtool
for seed in $(seq 27301 27340); do
  if [ "$seed" -le 27324 ]; then split=train
  elif [ "$seed" -le 27332 ]; then split=validation
  else split=test; fi
  target/debug/devtool aim-data "$seed" 6 > "$data/$split/$seed.json"
done
python scripts/neural/targeting.py "$data" "$data/targeting.pt"
python scripts/neural/targeting.py "$data" "$data/targeting.pt" --evaluate-test
```

## 2. Learned gravity residual pilot

**Hypothesis** — The CNN improves predictions of novel trajectories early in the round, when the inferred map still leaves important gravity unexplained.

- [ ] Add an offline exporter under `src/bin/devtool/` that reuses the [world loader](../../../src/bin/devtool/world.rs) and [estimator replay](../../../src/bin/devtool/eval.rs). Put the first training entry point under `scripts/neural/`. Use one few-planet synthetic map and one 24-planet synthetic map. Freeze the published belief and observations **before** a held-out projectile launches. Include prefixes after approximately 8, 16, and 32 completed paths when available.
- [ ] Write the frozen analytic field and fixed spatial evidence as FP32 tensors. Use windows from post-cutoff launches for the loss and keep their tick data, measurement metadata, and evaluation-only truth in separate records. Document channel definitions, units, board transform, seed, observation cutoff, and belief version. Test that the inputs exclude label-shot samples and that the losses exclude input shots.
- [ ] Replay the analytic field and the current residual correction through the same Rust scoring path. A zero neural correction must reproduce the analytic baseline. Verify these invariants before interpreting training results. Keep floating-point tolerances separate from exact outcome assertions on cases with clear collision margins.
- [ ] Overfit a batch from one layout with a small three-layer CNN, 16 to 32 channels wide, on roughly a `32 × 24` grid. Predict acceleration corrections in world coordinates after undoing target normalization. Start with a noise-weighted curvature loss on short windows. Keep the physics calculation and loss reduction in FP32 or the existing reference precision. Confirm that improved training loss produces improved rollout on the batch.
- [ ] Start with 64 training, 16 validation, and 16 test synthetic layouts with disjoint seeds and up to 64 completed paths per layout. Include normal-density maps plus a few simple cases and vary launch sites and directions. Feature snapshots use 8, 16, and 32 completed paths. Score later launches, including a novel-launch subset. Use a single training seed for the first comparison. These counts are pilot budgets. Freeze the splits before choosing model settings.
- [ ] Compare four fields on the same published planets and observation cutoff: analytic only, current full-history residual as a reference, a simple spatial smoother over the same bounded evidence as the CNN, and the CNN correction. Before training, measure the gap between the current correction and the disclosed field at the three opening prefixes. The [existing benchmark](../../benchmarks.md#targeting) shows that the current correction can already help greatly on mature maps.
- [ ] Use paired explored-field RMSE on held-out layouts as the primary metric. Report 10- and 40-tick trajectory error, unexplored error, termination mismatches, and correction publication cost separately. Use the [estimator scorecard](../../estimator-evaluation.md) for collision censoring and explored masks. The geometry is frozen during this comparison. Show per-layout results and use layouts as the unit for any intervals.
- [ ] If the CNN improves over the conventional corrections on validation, confirm across three training seeds and the frozen synthetic test set. Check transfer on at least five independent, unused disclosed captures if available. Use real observed trajectories for outcome checks. Report the available sample size. If gains are limited to repeated launch families or a few layouts, investigate how the data was generated before scaling up.

### Test bounded evidence and mid-round map revisions

**Hypothesis** — A fixed spatial summary preserves useful early evidence, and a learned correction remains valid when recomputed against a revised analytic field.

- [ ] Keep the decoder fixed and compare two evidence budgets. Use the current correction with its full history and the existing stratified 12,000-row replay benchmark as reference points. Add a long synthetic stream with early near passes followed by many repeated launches elsewhere, then a late launch back through the early region. Run well past the retention cap. Report early and late p50/p95 update time, actual live evidence size, and late errors for both regions. Account for queued input and temporary work as well as persistent state.
- [ ] Replay planet additions, moves, and removals. Each prediction uses a matching analytic field and learned correction. Keep an intentionally stale pairing as a negative control and check that newly explained gravity is counted once. Report first- and later-publication error and publication delay. Include a reset case to verify that evidence cannot cross a map boundary.
- [ ] If the fixed summary loses important evidence, try retaining a capped set of informative short trajectory windows. Consider a GRU or CDE only after isolating which evidence aggregation or observation timing failure it would address.

## 3. Verify both components against changing beliefs

This is a required step before live use. A snapshot is fixed for an individual calculation and gets replaced as the estimator publishes. Network weights stay fixed within the round. The model adapts by consuming updated inputs.

- [ ] Replay sequences of real or synthetic estimator publications from round opening through mature maps. Include gradual refinements, planet additions and removals, and map resets. Use recorded publication times where available. Otherwise use labelled synthetic timing runs with varied delays. Identify each publication by map epoch, sequence, and analytic version. Keep complete publication sequences grouped by layout when splitting data.
- [ ] Exercise a proposal that finishes after the next belief publication. Treat it as a candidate and reverify on the latest relevant field, roster, and energy before accepting it. Add a case where a candidate passes old-state verification and fails current-state verification. Apply the same cases to conventional targeters. Exercise position changes, round boundaries, and fallback when a newer verification misses the decision deadline. Report time to the first usable shot, rejections, fallback frequency, and hit outcomes around changes.
- [ ] Exercise residual predictions that finish out of order or during reset. Track map epoch, analytic field version, and evidence cutoff. Publish a correction only with its input field and prevent delayed work from replacing a newer result. Compare the combined field after changes with the previous matched pair and with the current analytic field alone. Include a negative control that pairs a new planet with the old correction.
- [ ] If static training transfers poorly, add causal examples drawn from intermediate and changing estimated fields. Keep the existing estimators and targeters as comparison arms and change one learned component at a time.

## 4. Follow-up after the two pilots

- [ ] If the residual pilot exposes errors traceable to missing or misplaced planets, test a learned planet proposal or a learned estimator as a separate replacement. Hold the selected correction and targeting method fixed during that comparison.
- [ ] Move to paced, paired referee games once the component shows a held-out gain and passes the changing-belief replay. Compare each component independently before combining them. Add a learned fire-or-wait policy when a closed-loop test can measure energy and timing tradeoffs.

Before opening the test split, choose the strongest comparison arm and record the smallest useful gain for each primary metric using validation results. Report each pilot as pass, stop, or inconclusive. Record fixed-snapshot and changing-belief results separately. An inconclusive pilot can justify more held-out layouts before a larger model or training corpus.

Each run should record the source revision, data and model configuration, split manifest, device, precision, seed, and scoring output. Keep checkpoints and generated datasets outside Git. The first deliverable is a reproducible offline comparison and portable checkpoint. Scale training only when the pilot identifies what is limiting it.
