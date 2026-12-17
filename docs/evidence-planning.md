# Does an extra shot of planning help with imperfect information?

**Keep long-horizon energy planning out of the bot.** In eight held-out
layout replays, planning for one more opportunity lost a median of one
intercept relative to selecting the highest immediate probability. Planning
eight ahead lost half an intercept. Separating the decision to wait from
the decision to switch routes exposed a more promising question. Can we
skip a weak shot without replacing good shots with slower ones?

## What changed when we took away hindsight?

The [earlier schedule](ceiling-energy.md) already knew which offerings
would succeed. Here we pay for misses too. All policies use the same
imperfect estimate of success, observe the same recorded opportunities,
and carry their own remaining energy forward. These are counts of distinct
opponent lives intercepted before a recorded deadline. They cannot be
converted to live kills/min.

| Policy | Launches | Intercepts | Median paired change per layout | Mean ± sample SD |
| --- | ---: | ---: | ---: | ---: |
| Highest immediate probability | 333 | 94 | — | — |
| Plan one opportunity ahead | 325 | 86 | −1 | −1.00 ± 1.41 |
| Two ahead | 316 | 86 | −0.5 | −1.00 ± 1.60 |
| Four ahead | 306 | 87 | −0.5 | −0.88 ± 1.55 |
| Eight ahead | 302 | 86 | −0.5 | −1.00 ± 1.69 |
| Sixteen ahead | 302 | 86 | −0.5 | −1.00 ± 1.69 |
| Highest probability per energy | 334 | 74 | −3.5 | −2.50 ± 2.56 |
| Eight ahead, force a launch when affordable | 333 | 86 | −1 | −1.00 ± 0.93 |
| Eight ahead decides whether to wait, immediate probability picks the shot | 302 | 95 | +0.5 | +0.13 ± 1.13 |

The last two rows are follow-up tests. **Making waiting the only use of
the planner** saved 31 launches while adding one intercept overall. It
improved four layouts, tied two and lost two. Reversing training and
evaluation yielded 195 vs 191 intercepts across 18 layouts with 674 vs
722 launches and median change zero. Full eight-step planning scored
191 there too. Neither panel establishes a benefit from waiting. The
reverse split reuses the same cohorts and is a sensitivity check.

## Why saving energy looked attractive

We trained on 18 Jolly layouts (517101–18) and evaluated on eight
(518201–08). The first cohort supplied 847 real paid launches with
recorded target, predicted flight time and a matching replay decision.
For each path-count group (under 60, 60–127, 128+) and predicted flight
band (upper limits 20, 40, 60, 90, 120 ticks, then longer), we used
`(opponent kills + 1)/(launches + 2)`. Unfinished launches counted as
failures. Across 401 matching historical launches on the test layouts,
the model predicted 48.0% success and observed 48.1%, with mean squared
probability error .161 vs .250 for predicting 50% throughout. These
checks cover the historical policy's choices. They give no guarantee
about unchosen alternatives.

For a proposed shot costing v with current energy E, score its success
probability plus the future value of E − v. Waiting preserves E and
yields only its future value. Estimate that value by repeatedly drawing
the next nonempty menu and intervening passive income from the training
cohort, averaging over **all** transitions at each step. For each draw,
take the best affordable shot or wait, using the previous step's value
for the remaining energy. Start with zero future value. Each death or
round end cuts off the value of savings, which happened on 330 of
1,002 training transitions. Passive income rounds to the nearest energy
unit for this calculation. The model pools game phases and ignores
future transfers, pending shots and correlations between successive draws.

The eight-step model valued five extra units of remaining energy at
0.169 expected intercepts when going from 0 to 5, 0.082 from 10 to
15, and just 0.038 from 20 to 25. At sixteen steps those numbers
rounded identically. This model predicts that spending the last five
units should require a bigger improvement in success probability.
Whether the predictions correctly distinguish faster and slower
alternatives is the crucial assumption.

## Where the substitutions failed

We also rescored one request at a time at its recorded energy, ignoring
earlier alternative decisions and pending shots. On 65 dispatches in
the test cohort the eight-step policy and the immediate policy both
launched but chose different controls. The planner saved 495 energy
in aggregate and increased mean predicted flight from 29 to 48 ticks.
The two policies had 59 and 58 geometric hits respectively. Once we
required arrival by the recorded victim's death, those became **13
and 35**. Requests can repeat, so these counts are diagnostics only.

Of 59 changes aimed at the same victim, 45 involved a target that the
historical Einsteinbot killed. The planning alternative hit the intended
victim in time in 4 of 45 cases vs 25 for immediate probability. Allowing
30 extra ticks on those lives moved the counts to 41 and 42. For the
other 14 changes the corresponding counts were 4 and 9. The original
winning shot sets its replacement's deadline, which strongly favors
faster shots. The smaller second group is a useful check on this bias.

## Sensitivities and reproduction

- Use the ordinary fitted 8° [menu replay](ceiling-replay.md) in recorded
  order, including both selected shots and returned hits with an intended
  victim. Test histories supplied 473 nonempty opportunities. Reconstruct
  energy from 20 at spawn, 4 per second, recorded transfers and the
  evaluated policy's own spending. Round clocks to 60 Hz. Require energy
  at dispatch. Skip requests through launch and launches crossing an
  own death. Suppress repeat targeting of a life through the predicted
  hit step. Break equal probability ties by lower cost then shorter
  flight. Score each opponent life once using the referee map, frozen
  roster and the launch tick as the first flight tick. Truth only enters
  scoring. Future decisions never read the score.
- The main comparison delays launch three ticks. With zero and six ticks
  the median paired eight-step changes were −2 and zero respectively.
  Removing all transfer income gave −1. Giving 12 or 30 extra ticks for
  lives originally won by Einsteinbot gave −1.5 or −1. These deliberately
  relaxed deadlines can credit hits after the recorded victim moved.
- Future menu availability, spawn timing, map evidence and incoming
  transfers still depend on the historical controls. Even a policy with
  more energy never gets to search higher velocities than the recorded
  menu contains. Real play could change all of these. Planning may behave
  differently in a duel where energy survives much longer.
- Generate the three inputs as described in the [ledger study](ceiling-energy.md#scope-and-reproduction),
  then run the commands below. The single-request diagnostic above uses
  `opportunities` and `choose` at each recorded whole energy, excluding
  requests crossing our death or predicting arrival after round end, with
  continuation tables 0 and 8. Count hits at the actual victim's deadline,
  then restrict the shared-target comparison to hits on that victim.

```sh
python3 scripts/ceilings/planning.py "$menus" energy.json races.json
python3 -m unittest discover -s scripts/ceilings -p test_planning.py
```
