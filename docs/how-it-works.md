# How Einsteinbot learns and aims

You can see your opponent, but the planets between you are hidden. The first shot curves away. Even if
it misses, everyone now knows something about the gravity along its path.
NewtonWars sends the positions of each finished shot to all the bots.

## Read gravity from the path

![Three positions along a shot. The gap between where it would coast and where it goes points toward the hidden planet. A second bend narrows the possible location.](images/bends.svg)

A tick is one step of game time. Take two dots one tick apart.
Repeat the same step to predict the third dot. The gap between your prediction and the real dot tells you how
gravity changed the shot. Do this all along the path and you get a
trail of little arrows. In the right panel we moved each arrow back
to the middle dot of its three samples to show the direction of pull there.

One arrow could come from a small nearby planet or a larger one farther
away. An arrow from another part of the curve helps narrow the search. In a real round
several planets pull at once, so each arrow shows their combined effect.
The bot looks for a collection of planets that explains many arrows together.

Why measure bends instead of replaying the whole flight on every possible
map? A small mistake near launch can send a simulated shot past the wrong
side of a planet. Everything after that looks wrong too. Measuring each
bend **where the shot actually went** keeps the next observation useful.

[Derive the bend from the server's physics](estimator-and-targeting.md#2-rows-compare-fields-not-simulated-paths)

## Explain the bends with a few planets

Think of sketching a map in pencil. With every new path, the **ordinary
estimator** nudges nearby planets to line up with the observations.
If it consistently underestimates the pull in one direction, it tries
adding a planet there. A path ending at a suspected surface helps pin
down the radius. A path that went straight through the supposed planet
is a reason to reconsider it.

There's a trap here. One long, gentle curve might give a hundred arrows
pointing the same way. Treat them as a hundred independent clues and
almost any little planet that improves the fit looks convincing.
The ordinary estimator gives less weight to repeated evidence like this.
[How the noise model works](estimator-and-targeting.md#3-likelihood-what-the-residuals-really-are)

## Use the map while it is still incomplete

Suppose the first shots suggested one big planet. A later shot curves
between two smaller ones. Moving the big planet a little at a time may
never fix that mistake.

That's why a single bot with default settings also makes fresh sketches.
The **sparse solver** starts with a blank map and asks which few planets
would explain the most bends. It first estimates how much of the bend it could explain by moving
existing planets. Then it looks for a new planet to explain the rest.
A coarse grid helps find starting points. The fitted centres can move
anywhere between grid points.

A client is one player. A worker is a thread helping that player fit the
map. The bot picks the worker count automatically at startup. With one
to three visible logical CPUs the ordinary estimator gets one worker.

| When | Which sketch guides the shot? |
| --- | --- |
| First few shots | Ordinary. The first fresh fit starts after five distinct finished paths. |
| Once a fresh map is ready | Sparse. Ordinary keeps learning in the background. |
| From 96 paths with several ordinary workers | Ordinary takes over for the rest of the map. |
| From 96 paths with one ordinary worker | The bot keeps refining sparse. It chooses ordinary for any aim where ordinary reports very little unexplained gravity. |

With more workers the ordinary fit can often catch up. The cutoff is a
choice tested in games, and a low estimate of missing gravity can be wrong.
[Compare the results](benchmarks.md#live-policy-comparisons) ·
[See the sparse maths](estimator-and-targeting.md#sparse-discovery)

## What can still go wrong?

![Shot review showing the dashed predicted path and the white observed path diverging near a planet](images/viewer-57-d937.jpg)

*Capture 57, decision 937. Follow the dashed prediction and the white
flight. The bot expected to hit a player. It hit a planet.*

Predicting a curve and knowing where a solid surface begins are different
problems. The ordinary map can add a little extra pull near observed paths
where its planets alone can't explain a bend. This **residual correction**
can steer a shot better, but it can't tell the bot what the shot will crash into.

The [inspector](map-inspector.md#layers) separates two kinds of doubt on
ordinary maps. **Fit uncertainty** asks how much a planet we found could
move while still explaining the shots. **Fog** asks where a planet could
still be hiding. Even a player appearing on the map helps clear fog.
A planet big enough to cover the spot where the player appeared would have prevented it.
Low fog alone cannot guarantee a safe route.

## Search ahead and check before firing

**A faster shot can arrive later.** Suppose we can fire now and hit in two seconds. A faster shot flies for
one second but needs a second and a half of recharge. It arrives half a
second later and leaves less energy for the next shot. If a rival will hit in 1.8 seconds, the bot should look for another target.

![A timeline compares an immediate two-second flight with a one-second flight after 1.5 seconds of recharge.](images/recharge.svg)

The bot starts exploring routes while it waits for energy. It checks
promising angles and speeds using the server's small physics steps on
the chosen map. It considers flight time, energy cost and projectiles
already in the air. Sometimes its own shot is already on course and
the best move is to wait. Before sending, the client checks whether
the players are still where it expected them to be.

In a one-on-one game with no map or paths yet, the bot deliberately
limits the first shot's speed to save energy. In [paired games](experiment-guide.md#when-speed-costs-time)
it could launch again about two seconds sooner.

[Why these ideas survived testing](experiment-guide.md) ·
[What more compute could buy](performance-ceilings.md) ·
[Exact decision rules](runtime-contracts.md#target-selection-and-shot-verification)
