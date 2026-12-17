# Research archive

[Start with the ceiling overview](performance-ceilings.md) for the main
findings, or [browse the techniques](experiment-guide.md). The studies
below keep the original methods, tables, failed attempts and caveats.
“Current” inside a study means the build it tested. For today's rules see
[how the bot chooses a map](estimator-and-targeting.md#which-map-and-which-pull)
and the [runtime contracts](runtime-contracts.md).

## The shortest route through the evidence

1. [Reveal the planets](ceiling-disclosure.md). How much does missing
   map knowledge actually cost in a live game?
2. [Keep the planets hidden](evidence-review.md). Which improvements
   can we get with the observations already on hand?
3. [Put the clock back](native-opening.md). Does a better offline fit
   arrive in time to change an opening shot?
4. [Play the whole round](whole.md). Why do the two- and ten-CPU
   experiments point in different directions?

## What limits play?

The first study gave the bot privileged information. The others separate
getting the geometry right, arriving first and spending energy well.
[Changing the game history](evidence-branching.md) explains the limits
of asking these questions from recordings.

- [Einsteinbot performance ceiling review](ceiling-disclosure.md)
- [What could a different decision have achieved?](ceiling-replay.md)
- [Could launching the same shot earlier win the race?](ceiling-races.md)
- [How much does planning several shots ahead buy?](ceiling-energy.md)
- [What does Gravitoast consistently do better?](ceiling-gravitoast.md)
- [Can the bot tell which routes it can trust?](ceiling-uncertainty.md)
- [Can we tell whether the bot got stronger?](ceiling-measurement.md)

## Learning from fixed observations

- [What can Einsteinbot learn from the evidence it already has?](evidence-review.md)
- [How much more gravity can we infer from the same observations?](evidence-inverse.md)
- [Which routes fail together on plausible maps?](evidence-ensemble.md)
- [Branching a real NewtonWars game](evidence-branching.md)
- [When does paying for a faster shot win the race?](evidence-survival.md)

## What changed in the live bot?

- [The Rust opening trial](native-opening.md) tests whether the more expensive inference arrives in time to help.
- [Discovery versus precision](late-mechanism.md) explains why a solver can be excellent after finding every planet and still lose on most maps.
- [Whole-round comparison](whole.md) covers the current handoff rule, corrected replay and the loss at ten CPUs.

## Lessons from earlier experiments

These are the lessons worth carrying forward from smaller studies.
The links open the full reports at the revisions that recorded them.

### When does more compute change the better map?

The sparse opening had a positive median gain at [all four CPU budgets](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-scaling.md)
on the same eight layouts. Under [controlled arrivals](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-pressure.md)
more compute let ordinary catch up sooner. Those results concern the
opening. They can coexist with a loss from continuing sparse refinement
later in the round.

Low unexplained gravity [saved ten of sixteen late fits](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/complete.md)
in one high-compute replay but saved none at one CPU. The early replay
used heuristic ranking on both maps. The [corrected comparison](whole.md#recorded-decisions)
restored ordinary ranking inputs and contacts. [Backlog-based switching](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/switchover.md)
also lost its initial advantage on fresh layouts. The open question is
which map will guide the **next launch** better on intermediate budgets.

Two earlier tests help explain why path count alone is unreliable.
At 60 paths the sparse advantage [depended on whether ordinary had time
to finish](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-handoff.md). Later, [refreshing a sparse fit](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-readiness.md)
helped three layouts and tied nine. Simply keeping the old fit missed
the benefit.

### Can we tell when the working map has gone wrong?

[Predicting the next path before fitting it](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/incoming.md) sounds like
a fair test. In replay it selected maps less effectively than checking
for unexplained impacts and a queue of waiting paths. On a
[well-provisioned machine](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/pressure-late.md), none of 138 late
decisions had an unexplained impact. The trial could barely test that
trigger. A useful next test would deliberately include games where the
estimator is caught up and still wrong.

- [One stalled map](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-stall.md) rejected a promising replacement at 30 paths and accepted the very same map at 60. The example establishes a failure mode. Its frequency is unknown.
- [Rechecking contradicted planets](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#rechecking-contradicted-planets) improved later fit in 22 of 23 accepted cases, all from three layouts. [Eight live trials](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#live-recovery-under-load-on-jolly) never published a recovery map.
- [Removing local gravity correction](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/late-correction.md) hurt ordinary aiming in an early replay. That replay omitted ranking and contact inputs. Use the [corrected results](whole.md#recorded-decisions) for comparisons between solvers.

### Can disagreement tell us when to search again?

An [earlier sparse fit](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-multi.md) agreed on the victim for
119 proposed shots. Of those, 113 hit on the true map. When the fits
disagreed, 26 of 75 still hit. A blanket veto would lose useful shots.
Use disagreement to decide where another search might pay for itself.

Cost matters. [Screening routes sooner](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-aim.md) preserved
geometric outcomes on 731 frozen requests, but extra hits from adjusting
angles often came too late. [Aiming on both maps](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/overlap.md) and
[averaging their forces](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/field-blend.md) offered little reason to
combine them. Blending worsened subsequent predictions on nine of twelve
layouts. A [sparse restart](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/proposal.md) helped some ordinary fits
but spent time that aiming directly on sparse could use.

### Which errors are still worth modelling?

A [shared gravitational potential](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-gp.md) improved opening
extrapolation on all 16 layouts with the older estimator. The gain
[largely disappeared after sparse fitting](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-potential.md).
Across 558 requests the alternative lost 13 geometric hits, with zero
median change per layout. Test new uncertainty models on whether they
distinguish a useful backup from another shot with the same failure.

### When should the bot wait?

[Planning one shot ahead](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-planning.md) lost a median one
intercept on eight held-out layouts. Of 91 [cheaper routes](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-cheap.md)
that still hit the same player, only 17 saved energy before a usable
recharge wait in the same life. In [duels against Gravitoast](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md),
only 14 of 165 shorter flights arrived earlier after recharge. Test
waiting for a better opportunity separately from changing shot speed.

The [bonus forecast](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#predicting-the-bounty-at-impact)
changed which kills earned extra points more convincingly than it changed
kill counts. The [independent replay](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#learned-best-experiment-and-independent-replays)
also found that clock assumptions mattered. The live bot still uses a
partial bonus for the inferred leader.

### Where should spare CPU go?

A [second aiming worker](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#what-happened-to-faster-decisions)
finished 738 decisions instead of 658 across four games. Launches fell
from 251 to 240. Many decisions were waits for projectiles in flight.
[Reusing the geometry](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#can-idle-targeting-workers-help-the-estimator)
could save work, but the race can change between requests.

On the estimator side, [trying one candidate at a time](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#one-candidate-in-live-play-and-recorded-timing)
helped discovery finish between arrivals. The live comparison still
allowed a loss or gain in kills/min. Compare the next useful launch
when shifting time between these jobs.

## Reproducing a study

Start with the build and workload named in the report. The
[analysis scripts](../scripts/ceilings/) use tables in [data/ceilings](../data/ceilings/),
including the [opening](../data/ceilings/confirm96.csv), [refinement at two CPUs](../data/ceilings/hp2.csv), [first](../data/ceilings/hp10.csv)
and [second](../data/ceilings/again10.csv) ten-CPU batches, and [actual launches](../data/ceilings/whole-shots.csv).
Run `python3 scripts/ceilings/native_scaling.py` from the repository root
to compare one, two, three and ten CPUs on the same eight layouts.
Check each report for repeated layouts. Private captures, temporary patches
and host-local directories may be unavailable.

### Earlier data in Git history

- [Identical builds](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/aapairs.csv) differed by as much as 25.5 kills/min.
  In [four longer games](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/long90.csv) the sparse bot gained kills
  in the first 15 seconds of every game. The median gain over the remaining 75 seconds
  was zero. [Controls and game length](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-scaling.md#how-much-can-two-identical-players-differ)
- The [earlier handoff](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/sw60.csv) lost a median 7.5 kills/min.
  [Adaptive switching](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/swhigh.csv) gained nine at ten CPUs, but the
  [repeat](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/swconfirm.csv) split evenly. See the [lower budgets](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/swlow.csv)
  and [trial design](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/switchover.md) before comparing the panels.
- [Early estimator baseline](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/p8/p8_results.csv) covers 32 captures.
  The [tournament format pilot](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/tournament-results/2026-12-09-format-pilot-final.csv)
  covers 104 games on just 12 layouts. [Why the format matters](tournament.md#why-format-matters)

### Original reports and scripts

The [original experiment guide](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md)
and [tournament notes](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/tournament.md)
preserve the earlier organization. The ceiling studies come from the
same snapshot. To extract it without changing your checkout, run

```sh
archive=$(mktemp -d)
git archive 54004c2 docs scripts/ceilings | tar -x -C "$archive"
```

For earlier work, the [estimator experiment tables](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md)
and [targeting and timing notebook](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md)
retain the full trial history. Superseded pilots and one-off diagnoses
linked from the studies open at their original revisions.
