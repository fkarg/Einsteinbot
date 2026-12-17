# How Einsteinbot learns and aims

In NewtonWars, planets bend shots and stop them on contact. A competitive server
usually keeps those planets hidden, but broadcasts the paths of finished shots.
Einsteinbot learns from everyone's shots. As more of the battlefield gets sampled,
the bot can aim through parts of the map where an earlier shot would have been a guess.

```mermaid
flowchart LR
    A[Completed shot paths] --> B[Estimate local pull from each bend]
    B --> C[Fit planets and publish a map snapshot]
    C --> D[Propose and verify shots]
    D --> E[Send when the shot can fire]
    E --> A
```

## Read gravity from the path

Compare three consecutive samples from a shot. The first two tell us where the
shot would go if it kept the same velocity. The difference at the third sample
shows how it bent.

```text
first sample     second sample    third if velocity stayed constant
     o----------------o----------------+
                                       |
                                       v  measured bend
                                       o  observed third sample
```

The bend suggests a direction to look for missing mass. Another shot passing
from a different direction can help locate the source.

The important shortcut is to **evaluate gravity along the path the server already
measured**. If the bot started at the launch point and simulated every proposed
map, an early error would move the simulated shot off course and change the
gravity it samples later. Using the measured path keeps each comparison local
and makes it cheap enough to try many maps. The server reports positions once
per tick, so the bot estimates the positions between reports and compares the
bend against a weighted average of the pull there. [Physics and derivation](estimator-and-targeting.md#2-rows-compare-fields-not-simulated-paths)

## Explain the bends with a few planets

The estimator starts with an empty map. It refits nearby planets when a new path
arrives, then uses spare time to try adding or removing planets. To propose a
new planet, it looks for places where its current map leaves a strong bend
unexplained. It tries a few sizes and distances in the direction of the missing
pull, fits promising candidates alongside the planets it already knows, and
keeps changes that earn their complexity. A shot ending at a suspected surface
can help place that surface once the path supports a planet there.

A long, smooth bend can leave a series of similar errors. Treating every sample
in that series as a separate vote makes it too easy to add a planet that merely
patches up a stretch of one path. The noise model accounts for shared position
samples and for the smooth pull of distant missing planets. A sharp nearby bend
still gives the search a reason to look for a new planet. [Noise model and map scoring](estimator-and-targeting.md#3-likelihood-what-the-residuals-really-are)

## Use the map while it is still incomplete

A single bot with the default planet prior runs two estimators in the
opening. If ordinary estimation has multiple workers, sparse discovery
ends at 96 completed paths and ordinary takes over. With a single
estimator worker, sparse discovery and refinement continue throughout
the map.

The **sparse solver** repeatedly starts from an empty map. It looks for a
small set of masses that explain the observed pull, discounting the part
that moving existing planets could already explain. This can give an
accurate field along observed shots even with a few misplaced disks.
It uses up to 300 acceleration samples to discover planets. With a
single estimator worker it then adjusts their centers and radii together
on up to 1,200 samples. It keeps the
original fit if this last step puts centers too close together or a
sampled path too far inside a disk.

The continuing sparse worker fits after 5, 8, 12, 16, 24, 32, 44, 60, 96 and 128
distinct completed paths, then every 64. If it falls behind, it skips
intermediate fits but keeps the observations. The ordinary estimator
continues learning from trajectories, spawns and contacts. It provides
the fallback until the first sparse result arrives.

With one estimator worker, from 96 paths onward the bot prefers the
ordinary map when the estimated
strength of the remaining gravity is below the existing threshold for
residual correction. Otherwise it keeps using sparse. It checks each new
decision because later observations can reveal missing planets.
[Why the two fits differ](late-mechanism.md) · [Full-game tests](whole.md)

Targeting uses one complete map per decision. On the ordinary map it
can also account for gravity the planets leave unexplained.
Near observed paths, it can add a **residual correction**: a small extra pull
inferred from bends the fitted planets still leave unexplained. This changes
the simulated flight, while the planet disks still determine where that flight
can collide with a surface.

There are several ways a map can be uncertain. A known planet may be weakly
pinned down. A remote area may have seen too few shots to rule out a missing
planet. A route may be sensitive enough that a small change in pull turns a hit
into a miss. The inspector shows fit uncertainty and unseen-planet risk
separately. The live estimator publishes one best map, and its fog and local
fit uncertainty leave some alternative maps unexplored. [Inspect a recorded decision](map-inspector.md#inspection) · [Residual correction](estimator-and-targeting.md#6-aiming-on-an-imperfect-map)

A player spawn also tells us where a planet cannot fit. When a distinct path
finishes, the estimator remembers the current player positions for this map.
The fog layer excludes centres too close to a spawn and allows only smaller
planets nearby. That changes the estimated pull of unseen planets while
leaving the fitted field and the estimated planet count alone.
[Spawn evidence and replay results](experiment-guide.md#spawn-positions-as-map-evidence)

## Search ahead and check before firing

When the bot sees just one opponent and has no map or trajectory
coverage yet, it caps its first shot at speed 10. This leaves energy
for a second attempt. The usual speed range returns as soon as our
shot is in flight. A new map can trigger a new probe. The cap applies
to standard play, including prepared shots. Flex modes keep their own
rules. [Duel opening experiments](duel-speed.md#slower-blind-openers)

The bot proposes angles and integer launch speeds. Faster shots cost more
energy, so it considers both flight time and how long it would take to afford
the shot. Short flights give errors less time to accumulate and opponents less
time to move or die. A shortlist of predicted hits can be reordered by a small
learned model that looks at the route's clearance, coverage, and sensitivity to
the residual correction. Ordinary search also forecasts whether another
projectile will reach the target first.

The default background worker starts sweeping possible routes at placement and
hands useful candidates to ordinary search. On mature maps a faster integrator
also helps put promising controls first. The bot checks proposed hits with the
server's smaller physics steps and the known player positions. An aim can become
stale while it runs, so the client checks the live state before sending. It also
tracks energy between replies and can schedule a shot just before the server will
have enough energy to fire it. [Shot selection and firing rules](runtime-contracts.md#target-selection-and-shot-verification)

![Shot review showing the dashed predicted path and the white observed path diverging near a planet](images/viewer-57-d937.jpg)

*On capture 57, decision 937, the bot predicted a player hit. The actual shot
hit a planet. The prediction uses the belief available at aim time.*

## See where these ideas hold up

A map can predict gravity well along observed corridors and still miss planets
elsewhere. A hit on a disclosed map held still in replay can disappear in a live
round when a player moves or another shot arrives first. The project measures
field accuracy, trajectory error, shot outcomes, and live game strength
separately. Disclosed planets are used to grade these experiments, with an
explicit oracle mode available for local targeting diagnosis.

- Read the [benchmarks](benchmarks.md) for what improved and under which conditions.
- Browse [experiments and lessons](experiment-guide.md) for ideas that failed, helped in replay only, or earned a place in the default.
- Use the [estimator scorecard](estimator-evaluation.md) or [tournament protocol](tournament.md#9-history-and-strength-tournament-protocol) to understand how comparisons are made.
