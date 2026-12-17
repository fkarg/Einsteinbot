# Comparing live bots

For new seeded local matches, use the tournament runner and scorer in the
sibling checkout at `../NeumannWars/scripts/tournament/README.md`. It runs
the Rust arena headlessly, withholds planets and starts after all entrants
have negotiated. It can also score the earlier C referee league logs in a
separate report. The C referee campaigns now live under
`../NeumannWars/scripts/tournament/legacy/`. Einsteinbot keeps its own build,
capture and estimator analysis scripts under `scripts/harness/`.

Use [the client guide](usage.md#paired-games-on-jolly) when reproducing
the older paired experiments. Keep the runner, round length, energy
regeneration, byte budget and opponent builds with every result.

## History and strength tournament protocol

1. **Decide which question the match answers.** Use duels to test whether
   a bot can win a race against one opponent. Use free-for-all games to
   include target choice and competition. Passive targets never deliberately
   fire but can still die, supply energy and score through debris.
2. **Match the starting state.** Freeze seeds, seats, opponents and CPU
   allocations. Check actual planet positions, player spawns, round length
   and complete referee scores. Mirror seats and rotate which build gets
   the first CPU allocation. Include identical-build repeats.
3. **Change one thing.** Compare release builds against strong historical
   versions and a pinned Gravitoast revision. Record thread limits and CPU
   affinity. Give each bot room for networking, estimation and targeting.
   A historical commit can bundle several improvements. Recreate individual
   changes before attributing a gain.
4. **Score paired differences.** Count non-self kills per playing minute.
   Report points separately, since bounties can change who wins. Split
   active and passive victims and report the opening separately from the
   full game. Keep both seat orientations, repeats and CPU budgets for
   one layout together when resampling. Report median, mean, sample SD,
   uncertainty interval, wins/ties/losses and the worst layouts.

## Why format matters

In the [format pilot](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/tournament-results/2026-12-09-format-pilot-final.csv),
104 games represented just 12 independent layouts. Four active players
with four passive targets worked for initial screening. About half the
points against active players crossed the nominal duel pairings. Adding
two passives raised total scoring from 123.1 to 130.6 points/min while
scoring against opposing active players fell from 47.3 to 35.4.
Use mirrored standalone duels to check head-to-head strength. The pilot
recommended five minutes with two passives. A duel with no passives is a
different test, as in the [opening speed experiment](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md).

[Original formats, builds and pilot records](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/tournament.md#december-9-results-and-follow-up)
· [Measurement noise](ceiling-measurement.md) · [Current comparisons](benchmarks.md#live-policy-comparisons)
