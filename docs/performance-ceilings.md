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

[Browse the research by question](research-archive.md) or follow the
studies below from the original measurement to the live policy.

## How much did knowing the map help?

In the [live disclosure study](ceiling-disclosure.md#live-disclosure-experiment),
we gave an earlier bot the real planets from the start. Across eight
layouts it beat both blind controls every time. The median gain against
their average was **15 kills/min**. Most of the difference appeared in
the first 15 seconds. That gave us a reason to rethink the opening.

The blind controls themselves differed by a median absolute 8.25 kills/min.
Changing one launch changes who dies, where they respawn and what every
bot learns next. The [repeatability study](ceiling-measurement.md) explains
why we also need comparisons where the game stands still.

## What the pause experiment tells us

An [earlier replay](evidence-review.md) held the roster and energy fixed
on 388 decisions across 26 layouts. Sparse used the latest checkpoint,
while ordinary could update on every arrival. Each number counts commands that
would hit a stationary player on the real map. Several decisions can
refer to the same victim. These are opportunities, even when there was
no time to fire them all.

![Early, a fresh fit yields 70 hits versus 31 with more time on the ordinary solver. Later they give 69 and 68.](images/compute.svg)

<details markdown="1">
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

<details markdown="1">
<summary>What would a genuine upper bound require?</summary>

Call the messages received so far the history. Imagine two equally
likely maps that produce exactly that history. Two shots are available.
Each hits on just one map, and they succeed on opposite maps. Even a
perfect blind chooser can only hit half the time. A chooser shown the
map can always hit. If a third shot hits on both maps, the blind chooser
can close that gap without ever deciding which map is real.

For a fixed distribution of games, the best blind policy maximizes
expected future reward given the history. Giving that policy the true
map can only improve or preserve its best achievable expectation, since
it could ignore the extra information. The same argument applies to
seeing future randomness. It does **not** order the scores of actual
bot builds using different searches, or say what happens on one layout.

We have neither all feasible commands nor the true distribution of
hidden maps and opponent responses. The [energy study](ceiling-energy.md#what-future-knowledge-adds)
does solve a narrower problem with fixed menus, income and deadlines.
The [branching experiment](evidence-branching.md) shows what it takes
to let a replacement shot change the game.

</details>

## Did better offline maps survive the clock?

The [alternative solver](evidence-inverse.md#results-on-independent-layouts)
cut median explored gravity error at 15 paths from 19.1% to 0.56% of the
error from ignoring gravity. On the same 26 layouts at 60 paths the
ordering reversed, from 0.02% for ordinary to 6.4% for the alternative.
That prototype could spread mass over a region. The [live Rust solver](native-opening.md)
fits solid planets under a smaller budget.

| Live change | Layouts | Median paired change |
| --- | ---: | ---: |
| Use sparse until path 96 instead of ordinary alone, two CPUs | 12 | +4.5 kills in the first 15 seconds |
| Same games, entire round | 12 | +10.5 kills/min |
| Continue refining instead of always switching at 96, two CPUs | 8 | +2.25 kills/min |
| Same refinement comparison, ten CPUs | 16 | −6.75 kills/min |

The full-round opening comparison ranged from −19.5 to +21 kills/min.
See [spread and intervals](benchmarks.md#live-policy-comparisons).
Subtracting 10.5 from the earlier disclosure gain of 15 would mix
different builds, layouts and opponents. **We haven't measured today's
remaining gap to a revealed map on matched games.**

The [full-round study](whole.md#live-strength) explains today's compromise.
A single client starts both solvers. With one ordinary estimator worker,
the bot keeps refining sparse and can choose ordinary from path 96 when
its estimate of unexplained gravity is small. With more workers it hands
off at 96. The comparison tested one and seven ordinary workers. Where
the advantage changes hands between them remains open.

## Why didn't finding more hits win more races?

The [shot search study](ceiling-replay.md#which-opportunities-survive-the-race)
found 171 extra geometric hits by searching a finer grid on the estimated
map. Then it charged each search its measured time, enforced energy and
counted each victim life only once. Across 26 layouts, a scheduler with
hindsight could turn the wider menu into a median **zero** extra intercepts
under strict deadlines. Restricted to the bot's chosen shot or a wait,
the median change was **−4** per 40 seconds.

This isolates two problems. A useful alternative has to arrive in time.
The bot also has to recognize it before seeing the outcome. The
[alternative-map study](evidence-ensemble.md#does-the-dependence-matter)
shows why that is hard. Among 338 pairs of routes, treating their errors
as independent predicted about 12 rescues. Evaluating both on the same
plausible maps predicted six. Only three actually rescued a miss.

## Where the limits are

These are interpretations of the linked studies. None gives a percentage
of perfect play. The comparisons interact, so their gains cannot be added.

| Question | Strongest evidence | What's still open |
| --- | --- | --- |
| Can we simulate a known shot? | The [integrator](estimator-and-targeting.md#1-the-physics-model) follows the server's substeps. Faster approximations help order proposals. | Rounding, collision edges and timing still matter. Measure command agreement and useful launches per CPU second. |
| Can we recover the planets? | [Ordinary often wins once both solvers find every centre](late-mechanism.md). Early sparse fits rescue missed configurations. | Separate discovery failures from parameter error. A small residual can still hide a wrong surface. |
| Can we find a better shot? | [Finer search](ceiling-replay.md) raised frozen hits from 951 to 1,122 on 2,935 requests. Median search time rose from 61 to 113 ms. | Which additional routes still win after paying for search and recharge? |
| Can we recognize a safe route? | [Alternative maps](evidence-ensemble.md) predicted shared failures. Early hits rose from 11 to 20 with nearby angles, concentrated on five of 26 layouts. | Can disagreement trigger a useful retry before launch? The whole-panel median gain was zero. |
| Can we beat another shot? | In [62 of 81 reconstructed losses](ceiling-races.md), the rival fired later. | Forecast the chance a target survives until impact using only information already visible. |
| Should we save energy? | [Planning one opportunity ahead](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-planning.md) lost a median one intercept over immediate selection on eight held-out layouts. [Cheaper shots](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-cheap.md) rarely funded a later launch. | Is skipping a weak shot useful when the next affordable opportunity is unusually good? |
| Can we learn by shooting? | Earlier deliberate [speed-3 probes](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#five-second-opening-dispatch-and-speed-3-probe-screen) lost kills in a small screen. Other players supply free observations. | Among otherwise comparable shots, can one distinguish competing maps before the next decision? |
| Where should spare CPU go? | [More aim decisions](research-archive.md#where-should-spare-cpu-go) can buy more waits. [Sustained refinement](benchmarks.md#live-policy-comparisons) lost at ten CPUs. | Measure the next useful action from another search versus another estimator update. |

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
   unmeasured worker counts before moving the boundary. [Live analysis](whole.md#live-strength)
4. **Try to change what the bot learns.** When two shots look equally
   good, prefer the path on which plausible maps predict different bends.
   Count only evidence received before it could influence another aim.
   Compare against the same roster shooting normally. Stop if the extra
   information arrives too late or costs more kills than it recovers.

## How to decide

Start with [historical captures](usage.md#offline-tools). Restore the
ordinary noise model, fitted path count, contacts and residual correction
when reproducing a decision. An [earlier replay](whole.md#recorded-decisions)
omitted inputs to ranking and collision checks. Match recorded choices
before interpreting small gains. A changed launch also changes the future.
[Branching a game](evidence-branching.md) needs the seed and authoritative
command timing. A client log alone cannot reconstruct every server tick.

Confirm promising changes in [paired games](tournament.md) against
Gravitoast and strong historical builds. Prefer the median paired change
in kills/min. Report mean, sample SD, interval, wins/ties/losses and
large losses by layout. Repeat identical builds to measure noise. Keep
repeated layouts together across budgets.

[Research archive](research-archive.md) · [Estimator scorecard](estimator-evaluation.md)
