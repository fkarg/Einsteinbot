# Einsteinbot project instructions

Einsteinbot is a Rust bot for NewtonWars. It learns the gravity field and collision geometry incrementally, maintains map uncertainty, and uses the latest belief to choose shots. The upstream checkout at `../NewtonWars` is the reference for the server build, game behavior, and wire protocol.

Optimization targets: kills/min, and by proxy map accuracy (for the estimator), shot accuracy, energy management, and everything else downstream.

## Working in this repo

- Keep transport, typed protocol events, game state, estimation, simulation, and targeting separate. Prefer small end-to-end experiments with local source, synthetic examples, or recorded games.
- Use disclosed planets only for evaluation, except in explicit oracle targeting mode. For the estimator, prioritize field accuracy in explored areas. Evaluate unexplored and whole-field accuracy, collision geometry, uncertainty, and trajectory prediction separately. Judge targeting by shot outcomes and game strength. Follow the [estimator scorecard](docs/estimator-evaluation.md).
- Read the [viewer–estimator coordination contract](docs/coordination/viewer-estimator-contract.md) before touching diagnostics, the inspector, scenario code, or shared docs. Respect file claims and stage explicit paths only.
- In the inspector, prefer visual layers, glyphs, and timelines. Make it easy to see why the bot chose a shot and what differed between prediction and reality.
- `Notes.md` is user-owned. Leave it untouched.
- The bot binary runs the tuned optimum: an improvement verified by measurement becomes the default, with no runtime experiment switches or extra options. Variants for comparison live in `devtool` or in builds of different commits.
- Bias towards Action: Experimentally verify improvements, if both options are pareto-optimal tradeoffs, or improvements are unclear or statistically insignificant, ask the user for default and keep the alternative variant in devtool.
- Don't ask questions that can be experimentally verified. Try to keep individual experiments <10mins, and go for cheaper 80/20 runs for earlier signals before longer runs.

## Verification

- Use the normal dev profile for local runs and scenarios. Run `cargo fmt --check` and `cargo test` for Rust changes.
- CI runs the same two on Linux, minus the six tests that judge elapsed time. Those only run locally.
- Before committing a runtime performance change, measure an optimized build against the baseline on a representative workload. Record the workload, builds, results, and limitations.
- Update the README performance section when a landed change alters measured results. Identify the build and the independent games, counting duplicates once.
- For local client checks, reuse an existing NewtonWars listener on port 3490.

## Documentation

- [How Einsteinbot learns and aims](docs/how-it-works.md) for the model and policy overview.
- [Experiments and lessons](docs/experiment-guide.md) for measured tradeoffs, failed ideas, and links to the original records in Git history.
- [Experiments waiting for jolly](docs/jolly-queue.md) for larger runs with their expectations and decision rules. Queue work here that a laptop should not run.
- [Runtime contracts](docs/runtime-contracts.md) for implementation guarantees and module interactions.
- [Usage and development builds](docs/usage.md) for setup, options, capture behavior, and tools.
- Commit periodically. Live bot binary has the tuned optimum, pareto-optimal alternatives with different tradeoffs may persist as an arm in devtool.

Keep project-wide instructions and pointers here. Update the relevant reference as runtime behavior or operator guidance changes. Keep detailed research records in Git history and summarize results that explain the current design in the experiment guide.
