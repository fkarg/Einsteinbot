# How Einsteinbot learns and aims

Start at **Einstein**, the white dot at the bottom. The bot expects its
shot to follow the dashed line up to **Curie**, the blue dot. Follow the
solid white line instead. See how early the paths separate near the
yellow ring?

[![Just above Einstein the white flight bends left of the dashed line and misses Curie.](images/shot-937.jpg)](images/viewer-57-d937.jpg)

*The bot predicted a hit. The shot sailed past Curie and eventually hit
a planet. [Full shot review from game 57](images/viewer-57-d937.jpg)*

That miss tells the bot something useful. NewtonWars hides the planets,
but it sends every bot the path of every finished shot. Even an opponent's
miss can help Einsteinbot aim.

## Read gravity from the path

Take two dots recorded one step of game time apart. Repeat that step
in a straight line. The gap between where you expected the third dot
and where it landed shows how gravity bent the shot.

![The third dot falls below a straight line. Arrows measured at two points along a curve point towards a possible planet.](images/bends.svg)

On the right, each arrow shows the pull at a different point on the
path. In this simple example they point towards one planet. In a real
game every planet pulls at once. The bot has to find a map that explains
all those arrows together.

<details>
<summary>Why measure little bends instead of replaying the whole flight?</summary>

Look back at the miss. Once the shot went left of the prediction,
it encountered different gravity. Even a tiny early error can spoil
the rest of a simulated flight.

By measuring the next bend **where the shot actually went**, the bot
can still use every turn of that loop to improve its map.

[How to calculate the pull between observations](estimator-and-targeting.md#2-rows-compare-fields-not-simulated-paths)

</details>

## Explain the bends with a few planets

Imagine the first few shots suggest one large planet. Then a shot
flies straight through the middle of it. What if there were two smaller
planets with a gap between them?

![A shot crosses the disk of a guessed planet. The same path fits between two smaller planets in a revised sketch.](images/redraw.svg)

Einsteinbot keeps a working map and nudges its planets as evidence
arrives. That's the **ordinary estimator**. It can get very precise
once it has the right planets.

A bot with default settings also tries a second approach.
The **sparse solver** periodically starts with a blank map. It looks for
a few planets that explain as many bends as possible. Starting over
gives it a chance to escape a bad first guess.

## Use the map while it is still incomplete

The bot chooses one map for each shot. Early on it usually uses the
fresh sketch. If the bot assigned several threads to the ordinary
estimator at startup, the working map takes over later in the round.

<details>
<summary>When does the bot switch maps?</summary>

The ordinary estimator runs throughout the game. The first sparse fit
starts after five distinct finished paths. Until a fresh map is ready,
the bot uses the ordinary estimate.

From 96 paths onward the choice depends on how many threads the bot
assigned to ordinary estimation at startup.

- **Several threads** — ordinary takes over for the rest of the map.
- **One thread** — the bot keeps refining sparse. It chooses ordinary
  whenever that fit reports very little unexplained gravity and
  reconsiders on the next aim.

Clients running together share the working map, and each draws its own
fresh sketches. One that joins late uses the shared map.
[Why the split helped](benchmarks.md#live-policy-comparisons) ·
[Exact rules](runtime-contracts.md#where-the-state-lives)

</details>

## Search ahead and check before firing

While energy builds up, the bot tries angles and speeds on its map.
It checks promising routes in small steps to see whether they reach
a player or clip a planet.

**A faster shot can arrive later.** Fire now and the shot lands in two
seconds. The faster shot flies for just one second, but after a second
and a half of recharging it arrives at two and a half seconds.

![Fire now and arrive in two seconds, or recharge for a second and a half and arrive after two and a half seconds.](images/recharge.svg)

Other shots are in the air too. If a rival will reach the target first,
the bot can look elsewhere. If its own earlier shot is already on course,
it can save the energy and wait.

## What can still go wrong?

Revisit the loop around Curie. The bot only needed to be a little
wrong about the pull near launch to miss. The picture alone can't tell
us which planet or assumption was responsible.

In the [inspector](map-inspector.md#shot-review), try replaying a miss
with the real planets on a server that shares them (`sendplanets 1`).
Does the same launch now follow the observed path? That's one way to
separate a bad map from a target that moved.

[See where the map was wrong](experiment-guide.md#learning-the-map) ·
[Explore the maths](estimator-and-targeting.md)
