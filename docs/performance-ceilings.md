# What would unlimited compute buy?

**We haven't proved optimality on any axis.** Given a map and a command,
following the server's physics is the best specified part of the problem.
Finding that map, choosing a command and predicting what the other players
will do are much less settled.

Imagine pausing the game just before the bot fires. First give it an hour
to think, with exactly the messages it has already received. Then let it
see the hidden planets. Finally let it see what the other players will do.
Those are three different advantages. Only the first is available through
more computation.

## What the pause experiment tells us

An [earlier replay](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-review.md) held the roster and energy fixed
on 388 decisions across 26 layouts. Sparse used the latest checkpoint,
while ordinary could update on every arrival. Each number counts commands that
would hit a stationary player on the real map. Several decisions can
refer to the same victim. These are opportunities, even when there was
no time to fire them all.

![Early, a fresh fit yields 70 hits versus 31 with more time on the ordinary solver. Later they give 69 and 68.](images/compute.svg)

<details>
<summary>All six comparisons, including future observation controls</summary>

| What we give the bot | Early, 8–29 paths (203 decisions) | Later, 30–59 paths (185 decisions) |
| --- | ---: | ---: |
| Ordinary estimator under time pressure | 24 | 32 |
| Time to finish ordinary work after each path | 31 | 68 |
| Wider shot search in the study | 31 | 70 |
| A fresh sparse fit from available paths | **70** | **69** |
| Ordinary fit with 15 future paths | 73 | 85 |
| True planet map | 107 | 95 |

</details>

**Early, the model mattered.** Waiting for the old solver to finish
recovered seven opportunities. A different fit recovered 46 relative to
the timed version, almost matching the result with future observations.
That motivated the [live sparse opening](benchmarks.md#live-policy-comparisons).

**Later, time mattered.** Letting the ordinary fit finish more than
doubled its hit count. At this stage the sparse result was similar.
This does not establish a universal switch point. The experiment predates
today's policy and changed the fit, correction and update frequency together.

**The remaining gap is unresolved.** An unlimited blind player could
weigh every plausible map and choose the action with the best expected
return given its observations. Two maps can agree closely along every
observed path but put a planet on opposite sides of the next shot.
The true-map result mixes information the player lacked with information
our methods failed to extract. Even that player uses a limited shot search.

## Where the limits are

These are interpretations of the linked studies. None gives a percentage
of perfect play. The comparisons interact, so their gains cannot be added.

| Question | Strongest evidence | What's still open |
| --- | --- | --- |
| Can we simulate a known shot? | The [integrator](estimator-and-targeting.md#1-the-physics-model) follows the server's substeps. Faster approximations help order proposals. | Rounding, collision edges and timing still matter. Measure command agreement and useful launches per CPU second. |
| Can we recover the planets? | [Ordinary often wins once both solvers find every centre](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/late-mechanism.md). Early sparse fits rescue missed configurations. | Separate discovery failures from parameter error. A small residual can still hide a wrong surface. |
| Can we find a better shot? | [Finer search](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-replay.md) raised frozen hits from 951 to 1,122 on 2,935 requests. Median search time rose from 61 to 113 ms. | Which additional routes still win after paying for search and recharge? |
| Can we recognize a safe route? | [Alternative maps](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-ensemble.md) predicted shared failures. Early hits rose from 11 to 20 with nearby angles, concentrated on five of 26 layouts. | Can disagreement trigger a useful retry before launch? The whole-panel median gain was zero. |
| Can we beat another shot? | In [62 of 81 reconstructed losses](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-races.md), the rival fired later. | Forecast the chance a target survives until impact using only information already visible. |
| Should we save energy? | [Planning one opportunity ahead](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-planning.md) lost a median one intercept over immediate selection on eight held-out layouts. [Cheaper shots](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-cheap.md) rarely funded a later launch. | Is skipping a weak shot useful when the next affordable opportunity is unusually good? |
| Can we learn by shooting? | Earlier deliberate [speed-3 probes](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#five-second-opening-dispatch-and-speed-3-probe-screen) lost kills in a small screen. Other players supply free observations. | Among otherwise comparable shots, can one distinguish competing maps before the next decision? |
| Where should spare CPU go? | [More aim decisions](experiment-guide.md#where-faster-computation-helped) can buy more waits. [Sustained refinement](benchmarks.md#live-policy-comparisons) lost at ten CPUs. | Measure the next useful action from another search versus another estimator update. |

## Experiments worth doing next

1. **Repeat the pause experiment on today's bot.** Match decisions at two,
   four and ten logical CPUs. Split the opening below 16 paths from the
   transition, then report 48+, 96+ and 128+ separately. Freeze exactly
   what had arrived. Compare the live fit, the same solver allowed to
   finish, and a more expensive independent blind fit. Score against
   withheld trajectories and disclosed geometry. Add future evidence
   and true planets only as separate diagnostic controls.
2. **Trace the missed kill.** Cross each map with normal and generous
   search. Did a timely hit exist among the generated candidates? Did
   the bot choose it, launch it and reach a living target? Knowing the
   best outcome in the menu measures ranking opportunity with hindsight.
   Recheck with only visible launches and charge for recharge and the
   next shot. Test waits separately from changing targets or speeds.
3. **Explain the high-compute loss.** At ten CPUs the refined arm lost
   a median seven geometric hits among actual launches and 4.14 percentage
   points of hit rate across 16 layouts. The second batch lost hits even
   with more launches. Compare the two solvers on those actual shots,
   then vary extra fitting and map selection independently. Test the
   unmeasured worker counts before moving the boundary. [Live analysis](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/whole.md#live-strength)
4. **Try to change what the bot learns.** When two shots look equally
   good, prefer the path on which plausible maps predict different bends.
   Count only evidence received before it could influence another aim.
   Compare against the same roster shooting normally. Stop if the extra
   information arrives too late or costs more kills than it recovers.

## How to decide

Start with [historical captures](usage.md#offline-tools). Restore the
ordinary noise model, fitted path count, contacts and residual correction
when reproducing a decision. An [earlier replay](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/whole.md#recorded-decisions)
omitted inputs to ranking and collision checks. Match recorded choices
before interpreting small gains. A changed launch also changes the future.
[Branching a game](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-branching.md) needs the seed and authoritative
command timing. A client log alone cannot reconstruct every server tick.

Confirm promising changes in [paired games](tournament.md) against
Gravitoast and strong historical builds. Prefer the median paired change
in kills/min. Report mean, sample SD, interval, wins/ties/losses and
large losses by layout. Repeat identical builds to measure noise. Keep
repeated layouts together across budgets. In the [old disclosure study](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/performance-ceilings.md)
a true map from the start gained a median 15 kills/min on eight layouts,
but two identical controls differed by a median absolute 8.25. Neither
number estimates the remaining gap on today's bot.

[Research archive](research-archive.md) · [Estimator scorecard](estimator-evaluation.md)
