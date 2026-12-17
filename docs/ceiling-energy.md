# Q2. How much does planning several shots ahead buy?

> This study predates the sparse opening. The [fixed-evidence comparison](evidence-review.md) tests how much the bot could recover while staying blind.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**Energy matters, but long-range planning has little room once the
bot can identify a cheap shot that will land.** On the ordinary fitted
map searches, perfect planning beat that greedy rule on 12 of 26
layouts. The median gain was zero. I would first investigate how to
find and recognize more of those shots within the launch deadline.

## Where the energy went

We reconstructed the 26 Jolly games from the server's kill log and the
capture's ordered launch and respawn events. In NewtonWars
`simulation.c`, the server charges velocity before the tick's 4/60
income. A kill transfers half the victim's remaining energy to the
killer, regardless of score bounty. Each death resets the victim to 20
and launches ten free debris shots.

| Energy over the panel | Units |
| --- | ---: |
| Start plus 40 seconds of recharge per game | 4,680.00 |
| New balances after 481 deaths | 9,620.00 |
| Balances forfeited at those deaths | −2,522.29 |
| Transfers from opponents | 2,013.95 |
| Left at round end | −166.66 |
| Spent on 1,293 deliberate launches | 13,625.00 |

All 1,171 energy replies reconciled to an integer tick within 2.64 ticks
of receipt. The energy cap never bound. Net respawn income paid for
52% of spending. The median completed life contained two paid shots.
Only 51 deaths left at least 10 energy, the median shot cost. Five left
at least 20. A large pool of unspent energy across games can be
misleading when it is split among hundreds of short lives.

Of 1,293 paid shots, 607 killed an opponent. The remaining shots cost
5,954 energy (44% of spending), including shots still flying at round
end. The controller marked 251 launches energy-limited, with nine
launches missing a plan. Of the 251, 64 killed an opponent and 196
followed an unsuccessful shot in the same life. This is hindsight.
The first shot could still be in flight when the next search starts.
Skipping a miss can forfeit information, and any savings expire on death.

## What future knowledge adds

We replayed 2,935 recorded decisions between the first and last observed
paths. Cancelled requests are outside this sample. Both selectors know which
controls would intercept an opponent on the disclosed map by that
opponent's recorded death. **Greedy** takes the cheapest affordable
intercept now, skipping lives already covered. **Optimal** can also
see all future menus, pass up an intercept, change targets or save
energy for a later shot. A third run lifts the spending constraint.
All use the same available controls and the same three-tick delay
(50 ms). Counts are distinct opponent lives per 40 seconds. Every
difference below is paired within a layout before summarizing.

| Search | Median optimal | Optimal − greedy median | Mean ± sample SD | Layouts improved | Median gain from free shots over optimal |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fitted, 8° | 20.5 | 0 | 0.46 ± 0.51 | 12 | 3 |
| Fitted, 1° | 25 | 1 | 1.00 ± 0.89 | 17 | 3 |
| Disclosed, 8° | 23 | 1 | 0.65 ± 0.63 | 15 | 3 |
| Disclosed, 1° | 29 | 1 | 0.88 ± 0.86 | 16 | 3 |

On the fitted 8° searches, removing transfers from kills reduced the
optimum by a paired median of one. Free shots helped every layout,
but lifting the budget only applies to controls already in the menu.
The original search still limited which velocities appeared.

**Why the ceiling can be below the 24 observed median paid kills.**
The fixed schedule cannot hold a control until it becomes affordable,
and the bot's own recorded kills set unusually tight deadlines for
replacing them. At zero, three and six ticks of delay the fitted 8°
optimum had medians of 24, 20.5 and 14. Giving 12 extra ticks only for
victim lives Einsteinbot originally won moved those medians to 24.5,
24 and 23.5. This deliberately permits some hits after a recorded
respawn. It tests sensitivity to censoring. The paired median advantage
of planning was 0.5, 0 and 0 under strict deadlines and 1,
0.5 and 0.5 under relaxed deadlines.

With the same three ticks of latency, denser fitted search increased
the optimum on all 26 layouts by a median of 5.5 under strict
deadlines and four with grace. Disclosing the map at 8° added a median
of two under either rule. These comparisons assume equal completion
time and perfect selection. They motivate checking whether more routes
can be found cheaply and recognized online. They cannot establish a
live gain from spending more CPU.

## Scope and reproduction

For each request, score the chosen control and returned hits with
positions frozen at dispatch. Round the request clock relative to
round start to the nearest 60 Hz tick. Reject launches that cross our
respawn or reach the board, merge slots on the same tick, and count
ties at the victim's death as successes. A shot launched at step t with
a flight of n ticks hits at t + n − 1 because the server simulates it
on the launch step. Shots may outlive the shooter.
Each slot can use one control. For each opponent life only the cheapest
valid control in the slot matters. Dynamic programming retains the
least spent since reset for each count and set of covered lives that
can recur. A reset clears spending, preserving credit for earlier shots.

A rounded clock can assign the wrong life around a respawn. Dropping
opponent lives with deaths within two ticks of dispatch in the fitted
three-tick replay reduced the optimum by a median of five. That also
drops legitimate reactions to new positions. A better replay would
use the position event's sequence number to identify each spawn.

The optimum is exact for that restricted schedule. It freezes future
searches, roster, rewards and respawns even if a different shot would
change them. It ignores control traffic, projectile replacement and
new collisions after dispatch. The greedy rule has perfect knowledge
of each immediate outcome. Its gap to optimal leaves the value of
learning that outcome unresolved.

Run with the same game directories as the menu replay, in numeric
seed order (517101–517118 then 518201–518208), with one menu file
per game numbered from `0.jsonl`. Each directory contains
`server.log` and `einstein.sqlite3`, with the played round in capture 2.

```sh
python3 scripts/ceilings/races.py "${games[@]}" > races.json
python3 scripts/ceilings/energy.py --races races.json --menus "$menus" \
    "${games[@]}" > energy.json
python3 -m unittest discover -s scripts/ceilings -p test_energy.py
```

The JSON contains one ledger per game. Under `schedules`, `fit.3`
selects the fitted map, ordinary spacing and three ticks of delay.
`truth` uses disclosed planets, `_dense` selects 1° spacing and
`relaxed` gives the extra 12 ticks on recorded wins.
