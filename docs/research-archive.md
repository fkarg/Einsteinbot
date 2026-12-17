# Research archive

Start with [what worked](experiment-guide.md), [what remains open](performance-ceilings.md)
or [measured performance](benchmarks.md). The links below open the reports
as they stood at `54004c2`, including superseded proposals, reproduction
commands, build IDs and links to per-game data. Read recommendations in
the context of that revision. Some scripts in [scripts/ceilings](../scripts/ceilings/)
cite these historical filenames.

With the Git history available locally, read one report or extract the
whole snapshot into a new temporary directory without changing the checkout.

```sh
git show 54004c2:docs/whole.md
archive=$(mktemp -d)
git archive 54004c2 docs scripts/ceilings | tar -x -C "$archive"
```

Follow the build instructions inside each record. Patches often target
an earlier revision. Private game captures and host-local run directories
are separate from the tracked tables.

The raw tables remain in this checkout, including the [opening](confirm96.csv),
[refinement at two CPUs](hp2.csv), [first](hp10.csv) and [second](again10.csv)
ten-CPU batches, and [actual launches](whole-shots.csv). Use the linked
reports for column definitions and repeated layouts.

## Limits of earlier builds

- [Einsteinbot performance ceiling review](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/performance-ceilings.md)
- [What could a different decision have achieved?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-replay.md)
- [Could launching the same shot earlier win the race?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-races.md)
- [Q2. How much does planning several shots ahead buy?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-energy.md)
- [What does Gravitoast consistently do better?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-gravitoast.md)
- [Q4. Can the bot tell which routes it can trust?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-uncertainty.md)
- [Q5. Can we tell whether the bot got stronger?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-measurement.md)

## Learning from fixed observations

- [What can Einsteinbot learn from the evidence it already has?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-review.md)
- [How much more gravity can we infer from the same observations?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-inverse.md)
- [Spatial prediction from the same trajectory residuals](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-gp.md)
- [Which routes fail together on plausible maps?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-ensemble.md)
- [Branching a real NewtonWars game](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-branching.md)
- [Does an extra shot of planning help with imperfect information?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-planning.md)
- [When does paying for a faster shot win the race?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-survival.md)

## Making the opening fast enough

- [A native opening estimator under live load](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-opening.md)
- [Does the live opening improvement depend on compute?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-scaling.md)
- [How compute pressure changes the useful life of an opening fit](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-pressure.md)
- [Is the ordinary map ready for the handoff?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-readiness.md)
- [When to hand targeting back to the ordinary estimator](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-handoff.md)
- [Why seed 518205 became expensive](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-stall.md)
- [Can we afford better aiming on sparse maps?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-aim.md)
- [Does an equally reliable cheaper shot fund another kill?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-cheap.md)
- [Does an earlier sparse fit recognize a reliable shot?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-multi.md)
- [Does a shared potential still help after sparse inversion?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-potential.md)

## Choosing the map later

- [Choosing the aiming map after a sparse opening](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/switchover.md)
- [Which estimator should aim after the opening?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/whole.md)
- [Can the bot tell when the ordinary map is complete?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/complete.md)
- [Why does the ordinary map catch up?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/late-mechanism.md)
- [How much does residual correction help after handoff?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/late-correction.md)
- [Late sparse fits under Caeli's ordinary estimator allocation](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/pressure-late.md)
- [Can the ordinary estimator use a sparse restart?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/proposal.md)
- [Do two simultaneous aiming solutions improve the handoff?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/overlap.md)
- [Does blending gravity help during handoff?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/field-blend.md)
- [Can the next trajectory identify the better map?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/incoming.md)

## Tuning and live comparisons

- [Experiments and lessons](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md)
- [Does paying more for faster duel shots help?](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md)
- [Bot tournament: opponents, rating and plan](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/tournament.md)

The [main session log](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md),
[estimator experiment tables](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md), and
[performance studies](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md)
are preserved at Git revision `b066bbb`.
