# Does an equally reliable cheaper shot fund another kill?

**Keep the current policy.** On 26 historical layouts we found 91 cheaper
shots that preserved the same geometric victim and cost at most six extra
ticks to arrive. They saved 156 energy. Only 17 of those savings, worth
29 energy, preceded a later usable recharge wait in the same life. Even
the generous replay gained a median zero intercepts. In a separate server
check the rule lost a kill once and gained none.

## Which alternatives look equivalent at decision time?

Use the original recorded search and require a cheaper route to the same
predicted victim. Arrival is the greater of search duration and the
candidate's recorded recharge wait, plus predicted flight. Minimize
velocity within the allowed delay, breaking ties by earlier arrival.
For the screened variant require the stored hit model to give at least .90
probability and a predicted miss distance of at most one unit. Ignore
alternatives with victim doom of .04 or above, as in the
[earlier comparison](evidence-survival.md). The screen and delay limits
are exploratory. The policy never reads the true map or future launches.

**Observed.** We matched 1,237 paid launches to a predicted hit in the
live menus. The table counts distinct opponent lives intercepted with
12 ticks of grace on our own kills. The control had 617. The last two
columns count changes against the control, with savings carried forward
until the bot dies.

| Screen | Allowed delay | Swaps | Energy saved | Later shots advanced by earlier savings | Total change | Median per layout |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| No | 0 | 67 | 124 | 69 | −13 | 0 |
| No | 6 | 319 | 571 | 146 | −13 | −.5 |
| Yes | 0 | 1 | 1 | 0 | 0 | 0 |
| Yes | 3 | 58 | 72 | 21 | 0 | 0 |
| Yes | 6 | 91 | 156 | 28 | +1 | 0 |
| Yes | 12 | 137 | 342 | 36 | −3 | 0 |
| Yes | Unlimited | 215 | 791 | 45 | −73 | −2 |

At six ticks with screening, 25 layouts tied and one gained one intercept
(mean +.04, sample SD .20). Without carrying savings, all tied. All 91
replacements hit the same opponent on referee geometry with positions
frozen. Without screening at six ticks, 17 of 251 geometric hits lost
their original victim. Screening helped identify reliable alternatives.
Its benefit to subsequent launches was small.

**Limits.** We linked each launch to the most recent matching velocity and
angle since the preceding paid launch. We required the same shooter life
at dispatch and launch. We used the snapshot death counts for opponent
identity and the receipt clock relative to round start, rounded to the
nearest tick minus one, for launch time. In the control, 490 geometric
hits on lives won by the bot aligned exactly to the referee death with
this convention. Another 109 were one or two ticks late. These are
estimated times. A strict deadline at our own recorded kill excludes
slower alternatives even if no rival could have intervened. With that
deadline the screened six-tick rule lost 57 intercepts, or 48 when moving
both estimated launch times two ticks earlier. Extending those deadlines
to round end gave the same +1 as the 12-tick allowance. These sensitivities
preclude a confident gain.

We advance a launch at most 15 ticks per energy saved at four energy
per second. Cap the advance at the observed hold, projected wait left
after search and time since the most recent energy reward. Keep all other
decisions, deaths and rewards fixed. Several later shots can benefit from
the same savings because advancing a launch leaves its price unchanged.
This approximation cannot create new requests or rerank future shots.
Actual opponents might react to the changed launch and collect a share of
unspent energy on killing us.

## Server replay

We revalidated all 11,520 ticks on the [four Linux game traces](evidence-branching.md).
Replaying the traces on the Mac failed the unchanged-history check, so
we used the original Linux executable on Jolly. We changed one aim at
the original command tick and kept subsequent commands fixed. We counted
non-self kills in the next two seconds, excluding truncated windows.
Every listed replacement launched. Windows and rules overlap. There
were only two independent layouts.

| Screen | Allowed delay | Windows | More kills | Same | Fewer |
| --- | ---: | ---: | ---: | ---: | ---: |
| No | 0 | 15 | 0 | 15 | 0 |
| No | 3 | 40 | 0 | 38 | 2 |
| No | 6 | 53 | 0 | 49 | 4 |
| No | 12 | 75 | 2 | 64 | 9 |
| Yes | 3 | 7 | 0 | 7 | 0 |
| Yes | 6 | 14 | 0 | 13 | 1 |
| Yes | 12 | 17 | 0 | 15 | 2 |

**Inference.** The next useful question is whether a specific follow-up
shot becomes feasible with the savings. A blanket preference for savings
has little support even when the immediate geometry looks excellent.

## Reproduction

Use Python 3.10+ and the [26 numbered full evaluation databases](ceiling-replay.md#limits-and-reproduction),
[stored live menus](evidence-survival.md#reproduction) including the original
`firing.held_ms`, and [energy ledger](ceiling-energy.md#scope-and-reproduction).
The local study used `/tmp/ein-inverse.EioCxBya/hold`,
`/tmp/ein-survival.bthT5AUv/live` and `/tmp/ein-ceiling.WIFikdoI/correct.json`.
Each output row gives grace ticks, whether savings carry, extra ticks of
launch clock adjustment, totals, median, mean, SD and the layout histogram.

```sh
python3 scripts/ceilings/cheap.py "$captures" "$menus" energy.json
python3 -m unittest discover -s scripts/ceilings -p test_cheap.py
```

For the server check, apply [cheap.patch](../scripts/ceilings/cheap.patch)
to a separate copy of the branch driver. Repeat the final branch command
in [the server instructions](evidence-branching.md#run-it-again) on Linux.
Group rows with `full` true by `mode` (screen flag and delay) and count
the sign of `change`.
