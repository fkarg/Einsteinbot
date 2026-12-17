# When does paying for a faster shot win the race?

> The [duel follow-up](research-archive.md#when-should-the-bot-wait) revisits this question in live games.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**Keep the current selection rule.** Most of the [earlier five-intercept
opportunity](ceiling-replay.md#are-we-choosing-shots-that-are-too-slow)
comes from saving energy on shots that would succeed anyway. Testing
the original choices and alternatives stored by live clients gave a
median gain of zero timely hits from switching to the earliest arrival
at the same victim. Of 1,243 eligible choices, 36 offered a more
expensive route predicted to reach that victim sooner including
recharge. Even hindsight found only one to seven opportunities to turn
a loss into a timely hit that way. The range reflects unknown competing
arrivals after our own kills.

## Where the hindsight advantage came from

We reran the [energy schedule](ceiling-energy.md) for the ordinary 8°
search, charging measured search time. Give the scheduler the original
choice and permit just one kind of replacement per experiment. Every
replacement must fit the recorded search budget and cost at most the
original command. That budget can include anticipated recharge.
The scheduler separately checks available funds on its own timeline.
A wait stays a wait. Each row gives the increase in distinct opponent
lives intercepted over the best schedule of original choices alone.

| Replacement allowed | Median per layout | Total | Layouts improved | Median with grace |
| --- | ---: | ---: | ---: | ---: |
| Any | +5 | 126 | 26 | +6 |
| Keep the same successful intercept at lower cost | +4 | 99 | 23 | +4.5 |
| Rescue a miss or late arrival | 0 | 13 | 11 | 0 |
| Switch a success to a different victim and charge the original price | 0 | 5 | 5 | 0 |
| Only predicted faster shots | 0 | 3 | 3 | 0 |

For this decomposition a successful intercept uses the actual victim
in the frozen simulation. The scheduler knows the future. Rows overlap
and cannot be summed. Grace gives lives originally won by Einsteinbot
12 more ticks, limited by round end. A key question is how much longer
those victims could actually have survived if we had taken a cheaper route.

## Can the bot predict target survival?

Train on 18 layouts (517101–18) and reserve eight others (518201–08)
for scoring. These layouts have also been used in prior research.
At each recorded dispatch, predict the time until a given target dies
to someone other than Einsteinbot, including self-kills. When Einsteinbot
kills the target, stop observing that life. Its later fate is unknown.
Score each model by the mean negative log likelihood of these censored
observations, weighting layouts equally. Lower is better.

| Information added in order | Held-out loss |
| --- | ---: |
| Time since dispatch alone | 2.375 |
| Fewer than 96 paths fitted | 2.321 |
| Another opponent within 500 units of the target | 2.280 |
| An opponent's projectile headed within 15° of the target | 2.258 |
| An opponent with estimated power to reach it in 45 ticks | 2.250 |

The full model beat game phase alone on seven of eight layouts.
Paired change had median −.076, mean −.070 and sample SD .041.
Reversing the two cohorts improved 16 of 18 layouts. The projectile
test uses the launch direction and ignores gravity. It excludes speeds
at or below three and shots already past the target's distance at
constant speed. Opponent power uses the snapshot ledger and four units
of recharge per second. Each step refines the previous grouping. Fit
a constant death rate in each 15-tick interval through tick 120,
shrinking each subgroup toward its parent by 450 ticks of exposure.
Continue the last rate for longer flights.

## Does better prediction help choose a shot?

To check what the bot could actually have picked, we rescored the
original live decisions and their stored alternatives on referee
geometry. These are **individual decisions** with repeated chances at
the same victim. Exclude choices without a predicted hit and searches
that cross our death or the end of the round. That leaves 400 eligible
choices on the eight reserved layouts and 843 on the original 18.

Use the greater of recorded search duration and the bot's own
`wait_ticks`, then add predicted flight time. Each replacement must fit
the search budget. For the cost test, require the gain in predicted
survival until impact to cover .045 per extra energy unit, based on
413 paid kills for 9,244 energy in training. Ties keep the original.
The final row instead rewards savings at the same rate and permits
later arrivals. All five are exploratory.

| Replacement rule | Changed on eight layouts | Timely hits Δ | Censoring bounds | Hits Δ on reverse split |
| --- | ---: | ---: | ---: | ---: |
| Earliest arrival at same target | 44 | +2 | −1 to +4 | −1 |
| Earlier at same target with cost test | 38 | +1 | −1 to +3 | −5 |
| Earlier at any target with cost test | 44 | +3 | 0 to +5 | −3 |
| Earlier at any target with no extra spending | 42 | +3 | 0 to +5 | −3 |
| Cheaper at same target if savings offset survival loss | 168 | −76 | −111 to −5 | −170 |

Switching targets under the cost test had a paired median of +0.5
per layout, mean +0.38 and sample SD 1.06. It improved four layouts,
tied two and lost two. Allowing 12 ticks of grace erased its net gain.
Reversing the cohorts gave median zero, mean −.17 and sample SD .86.
These individual choices do not spend the energy saved. See
[sequence planning](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-planning.md) for experiments carrying
a budget forward.

## Why the replay control matters

We first used the 8° offline search on the same recorded dispatches.
Its policy call omits `set_energy_outlook`, which the live client uses
to charge wait time during ranking. Of 1,285 aimed choices surviving
search, 722 still exceeded the estimated balance at search completion.
We projected the snapshot ledger to dispatch, then added four units
per second. The first experiment let every shot launch immediately
at search completion. A sensitivity check delayed each shot until
projected energy covered it, rejecting shots that crossed our own
respawn. Neither case captures later energy transfers or re-aims.

| Same-target earliest arrival vs original choice | Eight layouts | Other 18 |
| --- | ---: | ---: |
| Offline choices, immediate launch | −1 | +2 |
| Offline choices, estimated recharge | +66 | +114 |
| Stored live choices, recorded wait estimates | +2 | −1 |

In the middle row, the apparent gain came with **cheaper** shots
available sooner. The median gain was +8.5 on the eight layouts and
+6.5 on the other 18. A policy that ignores wait time is a weak
comparison. The live client already accounts for it. Different map
publications, menu truncation, search durations and the live client's
other checks also differ, so this is not an isolated causal estimate
of the value of the wait calculation.

## What the bounds mean

Use the victim's recorded death as the strict deadline. Count ties as
hits. If Einsteinbot won, a later arrival could still succeed if no
competitor intervened. For each changed decision vary that unknown
deadline from the original death to round end, keeping one common
deadline when both shots would hit the same victim. Sum the minimum
and maximum paired differences separately. These are sensitivity
bounds under fixed rosters and competing schedules. They cannot capture
new responses or prove a gain in live kills/min. Our own kills can
also selectively censor easy targets, which limits the fitted model.

The model reads dispatch snapshots. The ledger death count matched
the position index in all 11,740 player snapshots after removing
duplicate consecutive positions. The schedule decomposition retains
the original rounded clock to reproduce the earlier result. The
individual decision analysis uses the snapshot identity instead.
Searches crossing our death or round end are excluded. If the
subsequent wait crosses either, that control scores zero.
The offline menu can reintroduce doomed targets. The stored live menu
excludes alternatives with recorded doom at least .04. Both approaches
ignore future cancellations, communication delay and slot overwrite.
Extra scoring time and new opportunities outside the menu are unmeasured.

## Reproduction

Use the [26 numbered evaluation databases and menus](ceiling-replay.md#limits-and-reproduction)
and [energy ledger](ceiling-energy.md#scope-and-reproduction) in the same order.

```sh
python3 scripts/ceilings/survival.py "$captures" "$menus" energy.json
python3 -m unittest discover -s scripts/ceilings -p test_survival.py
```

The first table uses the final hindsight rows. In the offline results,
`fit` means 8°, `False` assumes immediate launch after search and `True`
projects energy. Keys 0 and 12 give strict and grace counts. The reverse
split retains the original energy price.

For the stored-choice check, pass the alternate menu directory
`/tmp/ein-survival.SrkDl8hy` on Jolly as the second argument. Like the
captures these are temporary files. To regenerate, keep the same
snapshot reader, timing window and disclosed-map scoring function in
the menu patch. Replace the four searches by a single `fit` arm using
`choice` when `predicted_hit` is true and `decision.top_hits` with
`victim_doom` below .04 or absent. Copy `wait_ticks` as `wait` to
each control, use `flight_ticks - 1` for `ticks`,
`1000 × search_duration_ms` for `us` and `map_belief.paths_fitted`
for `fitted`. Use the recorded state and energy. With only this arm,
the script reports the recorded wait comparison and skips the offline
schedule decomposition.
