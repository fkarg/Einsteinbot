# Does an earlier sparse fit recognize a reliable shot?

**Yes. Keep the previous fit as a cheap second opinion.** On Jolly captures
the command chosen on the fresh sparse map hit an opponent on referee
geometry in 113 of 119 cases when the previous fit predicted the same
victim, compared with 26 of 75 when it disagreed. Rejecting every
disagreement lost timely intercepts. The most promising use is to decide
which shots deserve another search when spare capacity is available.

## Same shot, different map

We replayed the [sparse opening experiment](evidence-review.md) on Caeli.
For each historical dispatch use the newest completed checkpoint at 8, 15,
30 or 60 paths, holding that fit until the next threshold or path 96. Check
the selected angle and speed on a second fit from 5, 12, 24 or 44 paths
respectively. Both maps use the from-scratch all-solid solver. We used the
offline study checkpoints so 15/30 approximate 16/32 in the live schedule.
The previous map has strictly less evidence. Retaining a completed result
would avoid computing a second fit for each verification. Its information
can be stale, so agreement is evidence for stability and disagreement can
also mean we learned something new.

**Observed geometric hits / predicted-hit commands.** All shots use the
same dispatch roster. Any opponent collision counts on referee geometry.
Checkpoints were available in event order at dispatch. The offline solver
does not pay wall-clock latency. Repeated decisions can cover the same life.

| Panel | Paths received | Same victim predicted | Different victim or miss |
| --- | ---: | ---: | ---: |
| Caeli, 8 layouts | 8–59 | 26/27 | 7/24 |
| Jolly, 26 layouts | 8–14 | 22/23 | 7/23 |
| Jolly | 15–29 | 37/37 | 4/18 |
| Jolly | 30–59 | 54/59 | 15/34 |
| Jolly | 60–95 | 51/53 | 11/31 |

During paths 8–59, 20 Jolly layouts had samples in both groups. The
within-layout hit fraction was higher under agreement in 14 and tied in
six, with median difference 50 percentage points. Shorter flights tend
to agree more. Among flights predicted to take 40–79 ticks the counts
were 55/56 vs 12/28. At 80 or more ticks they were 27/31 vs 12/44.
These broad strata leave other differences uncontrolled. A single check
on a stored prior map took a median 166 microseconds on Caeli in the dev
profile, under concurrent load. This includes simulation only.

## Can we change the shot?

On 388 Jolly dispatches with 8–59 paths there were 194 commands, 139
geometric hits. We tested two other maps built on the same prefix as
the primary. The first extended the ordinary offline fit. The second
started from zero and used up to 145 acceleration windows instead of 300.
These incur extra fitting costs. With all three witnesses in agreement
90 of 90 commands hit, but 49 other hits lay outside this group.

* **Nearby replacements.** Among 32 top hits consider commands to the
  chosen victim at most as costly and slow as the original. Add offsets
  of ±0.1°, ±0.3°, ±0.6° and ±1.2° around the primary command. Require
  the fresh map still predict that victim without increasing flight time.
  Maximize confirmations, keeping the original on ties. The previous map
  alone switched 11 commands and lost three hits. Using all three witnesses
  switched 17, gaining three hits and losing one. The median change was zero.
* **A backup from another search.** On disagreement with the previous fit,
  try the choice from the independently aimed extension with residual
  correction. Accept any predicted victim at equal or lower velocity.
  Of 75 second searches, 42 offered an eligible command. Nine rescued
  misses and one lost a hit. Paired by layout the median gain was zero,
  mean +0.31, SD 0.88, range −1 to +3, with five wins, 20 ties and one
  loss. Caeli gained zero. Always trying this backup on Jolly recovered
  ten and lost four. On disagreement, the extension without correction
  gained seven and lost none, the diffuse map gained five and lost
  seven, and the ordinary corrected map gained two and lost nine.
  These were exploratory comparisons on the same histories.

## Does the additional work pay for itself?

We used the [recorded energy ledger](ceiling-energy.md), charging misses
as well as successes. Start with 20 energy per life, deduct launches before
the first eligible command by observed time, replenish 1/15 per tick,
omit transfers and spend on each affordable offered command. Count each
opponent life intercepted at or before its recorded death once. Reject
commands crossing our own death before launch, arriving beyond the round
or launching at or before the previous launch. The delay below applies
to every offer. In the last two rows also charge the archived second
search duration, rounded to ticks, even if its command was ineligible.
That search took a median 126 ms for the 75 disagreement cases. The
second map is assumed ready. Acquisition, verification and map fitting
time are excluded.

| Policy | 1 tick | 6 ticks | 12 ticks |
| --- | ---: | ---: | ---: |
| Fresh alone | 51 | 47 | 45 |
| Skip when prior disagrees | 47 | 44 | 42 |
| Skip disagreements leaving less than 10 energy | 48 | 45 | 43 |
| Skip when all three disagree with fresh | 51 | 47 | 46 |
| Corrected backup on prior disagreement, free search | 53 | 49 | 47 |
| Corrected backup on prior disagreement, charged | 51 | 49 | 45 |
| Corrected backup on every command, charged | 43 | 41 | 39 |

At six ticks, adding recorded transfers raised the fresh control from
47 to 53 and the prior veto from 44 to 49. Frozen offers and deadlines
omit changes in information, control traffic, collisions after dispatch
and opponent behavior. These are replay counts. **Inference.** The cheap
verification is useful for ranking which decisions need attention. This
panel gives little evidence for adding a blocking second search.

## Reproduce

Use the [inverse fit files](evidence-inverse.md#reproduction) and the
per-layout output of [the aim study](evidence-review.md#reproduction-and-limits).
Use a separate clean tree at 694b41b for the Rust replay, copying
[multi.rs](../scripts/ceilings/multi.rs) into `src/bin/`. Build with
`cargo build --bin multi`. Use the original NumPy/SciPy environment.
Set `study` to this revision's `scripts/ceilings` directory. For each
layout index `i` use the matching capture 2 database and candidate file.
Keep one directory per panel. The ledger contains the 26 Jolly games in
numeric seed order. Omit the final ledger argument on Caeli.

```sh
VECLIB_MAXIMUM_THREADS=1 python "$study/multi_maps.py" "$db" "$candidates" "$panel/$i.json"
target/debug/multi "$db" "$panel/$i.json" > "$panel/$i.jsonl"
# After running every layout
python "$study/multi_stats.py" "$panel"
python "$study/multi_backup.py" "$panel" "$aim" "$ledger"
python -m unittest discover -s "$study" -p test_multi.py
```

The backup script checks that the independently recorded primary decisions
match the fresh choices in speed, predicted victim, actual victim and flight
ticks. Referee outcomes are scored separately from the map votes.
