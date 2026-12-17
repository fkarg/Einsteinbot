# Branching a real NewtonWars game

> These experiments use the C referee. Check the [current tournament protocol](tournament.md) before running new matches.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**We can replay a round from the first command and change one shot at a time.**
We need the seed and authoritative command stream. The ordinary client
capture lacks the exact server tick on which each command took effect.

## Verify the unchanged history first

On Jolly, four new 40-second games used two layouts, each twice.
Einsteinbot `9e58f92-route-control` faced native Gravitoast `7aecdfe`,
Bohr `9cb828c` and Curie `e3379be`. The two games of a pair shared
the focal seat and initial layout. Each bot had two logical CPUs.
The server used 24 planets, rate 4, a 7-second board, an 8-second
start pause and a 60 Hz simulation.

| Seed | Run | Matching steps | Matching launches | Matching deaths |
| --- | --- | ---: | ---: | ---: |
| 519901 | A | 2,880 | 964 | 77 |
| 519901 | B | 2,880 | 863 | 69 |
| 519902 | A | 2,880 | 997 | 81 |
| 519902 | B | 2,880 | 1,016 | 83 |

All 11,520 steps matched, including the 480 warmup steps per game.
Launches include debris and warmup. Deaths include suicides. The
unpaced replay of 519901 A used about 0.27 CPU seconds in one run.
Starting a fresh simulation for each alternative was inexpensive enough
to avoid saving opaque process images.

[The server wrapper](../scripts/ceilings/branch.c) logs joins, departures,
angles, velocities, the controller's energy-check flag and their order
at each tick. Hexadecimal floating-point text preserves the exact values
accepted by the server. We compile the same simulation twice, once with
normal networking, once with commands from stdin and no clients. We
compare recorded and replayed launches, kill events with points, and
a 64-bit digest after each tick. The digest covers the map, clock,
active roster, energy, scores, pending controls, live missile states,
and completed trajectories. This checks the observed simulation,
excluding network buffers, names, rendering, unused slots and the hidden
random generator state. Reuse the same compiler, build flags, architecture
and C library. Floating-point details and random streams may differ
elsewhere.

## One changed aim

[The driver](../scripts/ceilings/branch.py) restores the original prefix
by replaying every preceding tick, checks all those digests, and requires
the first difference at the edited command's tick. It scores the next 120
ticks (two seconds) including that tick. For the aggregate we exclude
edits with less than two seconds left. The outcome counts all focal kills
excluding suicide. Windows can overlap. A later projectile or debris can
cause the difference.

We compared deleting the angle command with replacing it by a top hit
from the same decision. For replacements we require a unique matching
choice by velocity and angle rounded to .001° since the previous paid
launch. Compare the fastest **predicted flight** to the same victim if
strictly faster, or the cheapest alternative to that victim if strictly
cheaper. Break ties by the lower recorded score. These tests deliberately
ignore wait time when choosing. We apply the velocity and angle at the
original aim's server tick and restore the expected velocity on the next
aim if necessary. The server enforces recharge, armed controls, respawns,
projectile replacement, debris and collisions. We count a replacement
as launched only if the matching shot leaves before the next aim and
inside the window.

| Change | Full windows | Replacement launches | More kills | Same | Fewer | Fewer paid launches |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Skip | 202 | — | 0 | 110 | 92 | 199 |
| Shortest predicted flight | 76 | 60 | 4 | 44 | 28 | 40 |
| Cheapest | 103 | 103 | 2 | 72 | 29 | 13 |

All 210 paid launches matched exactly one prior decision. Each of the
397 changed replays first diverged at the edited tick. Sixteen had
short windows. Of 60 faster alternatives that fired, **36 launched
later** than the original. Median launch delay across those 60 was
9.5 ticks (158 ms). Fewer focal kills occurred in 16 of those 60
and in 12 of the 16 windows where the replacement failed to launch
before the next aim or deadline.

**Wait time substantially changes the meaning of speed.** All 76
fast alternatives cost at most the recorded decision's `energy`.
That field is the [search budget](../src/firing.rs), which includes
60 ticks of projected regeneration when the rate is known. Only 13
alternatives improved the recorded sum of wait and flight ticks.
All 13 launched, with 11 ties and two losses. Among the remaining
63, 47 launched and the outcomes were four gains, 33 ties and
26 losses. This is a retrospective split, not a policy test.

For example, on seed 519901 A, tick 510, the bot armed a speed-22
shot with 43 predicted flight samples. Its speed-23 alternative
needed only 41. The server launched them at ticks 511 and 526
respectively. Saving two flight ticks cost 15 ticks of waiting.
The ordinary scorer already includes wait time. A useful next test
would compare **predicted arrival relative to rival shots**, charging
for changes in when the next shot can fire.

These outcomes are conditional on all subsequent commands staying
fixed. Opponents would see the new launch and might react. Our bot
cannot spend savings or intentionally change its next command in
this replay. A death can change the next spawn and every downstream
shot. An alternative may lack the final centering applied to the
chosen shot. The two seconds are a sensitivity window, not a causal
estimate for a responding field. Only two layouts were tested.
The result justifies the replay method and warns against using
flight duration alone. It cannot rank live policies.
## Run it again

In a temporary harness, use a copy of the
[referee setup](usage.md#paired-games-on-jolly) with
`../NewtonWars-fork` at `df56f06` and
[`nw-reseed.patch`](../scripts/harness/nw-reseed.patch). The original
server copy had extra timing diagnostics. We separately replayed all four
unmodified histories using the fork's clean reseeded `simulation.c` and
obtained the same results. No changes to upstream are needed.

With `$study` pointing to this repo's `scripts/ceilings` and `$h` the
temporary harness directory, copy `branch.c` next to `simulation.c` and
build the recorder in place of the ordinary temporary server. Here
`display-headless.c` is the harness display stub. The graphical Linux build
can instead be built with the usual `display.c`, `-DTARGET_GLUT` and GL libraries.
Use Python 3.10+ without `-O`, since the validation gates use assertions.

```sh
cd "$h/server"
cp "$study/branch.c" .
gcc -O3 color.c config.c display-headless.c main.c network.c branch.c vector.c -lm -o nw
gcc -O3 -DBRANCH_REPLAY branch.c vector.c config.c -lm -o branch
cd "$h"
BRANCH=server/branch python3 "$study/test_branch.py"
HARNESS_ROOT=$PWD python3 pairs.py --arm A=control --arm B=control \
    --pairs 2 --concurrent 1 --opponents gravitoast,einstein,anchor \
    --opponent base --random-seat --rounds 1 --roundtime 40 --boardtime 7 \
    --startpause 8 --rate 4 --cores 16-31 --focal-cores 2 --opponent-cores 6 \
    --seed-base 519901 --base-port 4940 --display-base 255 --http-base 17300 --out runs
python3 "$study/branch.py" --validate server/branch runs/p*
python3 "$study/branch.py" server/branch runs/p* > all.jsonl
```

The original temporary Jolly directory was `/tmp/ein-branches.eYql7OEq`.
The driver requires one round, the focal player's played-round
capture 2, the usual four-player harness and no privileged energy or
other unrecorded commands. It aborts on mismatch. The extra recording
work could affect timing, so these runs should stay separate from
the ordinary performance benchmark.
