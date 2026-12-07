//! Model publication at complete speed-row boundaries on a frozen capture.
//! Oracle scoring and the unknown-spawn probe are diagnostics outside the timer.
use super::rays::{self, BASELINE, Density, Wave};
use super::spawn::SpawnCells;
use super::*;

const SPEEDS: &[i32] = &[
    4, 8, 12, 18, 24, 30, 40, 50, 5, 6, 7, 10, 15, 21, 27, 35, 45,
];
pub(super) const LIVE_DENSITY: Density = Density {
    label: "progressive_1_25deg",
    angles: 288,
    speeds: SPEEDS,
};
pub(super) const CHECKPOINTS: [usize; 3] = [4, 8, 17];
pub(super) const DENSITIES: &[Density] = &[
    BASELINE,
    LIVE_DENSITY,
    Density {
        label: "progressive_0_625deg",
        angles: 576,
        speeds: SPEEDS,
    },
];

pub(super) fn compare(
    case: &Case<'_>,
    rotation: usize,
    density: Density,
    future_spawn: Option<(u32, Vec2)>,
) -> Vec<Value> {
    let mut arms: Vec<_> = (0..2)
        .map(|i| run(case, density, (i + rotation) % 2 == 1, future_spawn))
        .collect();
    arms.rotate_right(rotation % 2);
    arms
}

fn run(
    case: &Case<'_>,
    density: Density,
    filtered: bool,
    future_spawn: Option<(u32, Vec2)>,
) -> Value {
    let world = WorldParameters::default();
    let radius = TargetingSettings::default().target_radius;
    let started = Instant::now();
    let origin = point(&case.origin);
    let mask = filtered.then(|| {
        SpawnCells::build(
            &case.belief.map,
            world,
            origin,
            case.players
                .iter()
                .filter(|(id, _)| *id != case.own)
                .map(|&(_, p)| p),
        )
    });
    let filter_setup_us = started.elapsed().as_micros();
    let mut tree =
        (case.paths_fitted >= MATURE_PATHS).then(|| Quadtree::new(&case.belief.map, world));
    let mut wave_us = started.elapsed().as_micros();
    let mut wave = Wave::empty(case.origin.clone(), density.angles);
    let score = |map, correction, players: &[(u32, Vec2)], &(victim, speed, angle): &Hit| {
        let path = simulate_corrected_targeting_shot(
            map,
            correction,
            &launch(case, (victim, speed, angle)),
            world,
            rays::HORIZON + 1,
            players,
            radius,
        )
        .ok()?;
        (path.termination == Termination::PlayerCollision(victim)).then_some(path.points.len() - 1)
    };
    let mut stages = Vec::new();
    let mut confirmed = BTreeMap::new();
    let mut shortlist_us = 0;
    let mut confirm_us = 0;
    let mut checked = BTreeSet::new();
    let mut rows = 0;
    let mut trace_us = 0;
    let mut index_us = 0;
    let future_roster = future_spawn.map(|(victim, position)| {
        let mut players = case.players.clone();
        players.retain(|(id, _)| *id != victim);
        players.push((victim, position));
        players.sort_by_key(|&(id, _)| id);
        ((victim, position), players)
    });
    for end in CHECKPOINTS
        .into_iter()
        .take_while(|&end| end <= density.speeds.len())
    {
        let started = Instant::now();
        let rays = Wave::trace(
            case.own,
            &case.origin,
            &case.belief,
            world,
            Density {
                speeds: &density.speeds[rows..end],
                ..density
            },
            rays::HORIZON + 1,
            &mut |p| tree.as_mut().and_then(|tree| tree.sample(p)),
        );
        let traced = started.elapsed().as_micros();
        let started = Instant::now();
        wave.append(rays, mask.as_ref());
        let indexed = started.elapsed().as_micros();
        trace_us += traced;
        index_us += indexed;
        wave_us += traced + indexed;
        rows = end;

        let started = Instant::now();
        let shortlist = wave.shortlist(case.energy, &case.players, case.own);
        let stage_shortlist_us = started.elapsed().as_micros();
        shortlist_us += stage_shortlist_us;
        let started = Instant::now();
        for control in shortlist.iter().filter(|&&control| checked.insert(control)) {
            if let Some(hit) = score(
                &case.belief.map,
                case.belief.residual_correction.as_ref(),
                &case.players,
                control,
            ) {
                confirmed.insert(*control, hit);
            }
        }
        let stage_confirm_us = started.elapsed().as_micros();
        confirm_us += stage_confirm_us;

        let oracle: BTreeMap<_, _> = confirmed
            .keys()
            .filter_map(|control| {
                score(case.truth, None, &case.players, control).map(|outcome| (*control, outcome))
            })
            .collect();
        let choice = confirmed
            .iter()
            .min_by_key(|&(control, ticks)| (ticks, control))
            .map(|(&control, &ticks)| {
                let actual = oracle.get(&control);
                json!({
                    "victim": control.0, "speed": control.1, "angle_millidegrees": control.2,
                    "flight_ticks": ticks, "oracle_hit": actual.is_some(),
                    "oracle_flight_ticks": actual,
                    "oracle_closest_approach": actual.and_then(|&ticks| closest_approach(case, control, ticks, world, radius)),
                })
            });
        let probe_hits = future_roster.as_ref().map(|(target, players)| {
            // Search a single unknown target. Keep the rest of the roster in
            // exact confirmation so other player collisions still count.
            let search = |spawn_only: bool| {
                wave.shortlist_in(case.energy, &[*target], case.own, |x, y| {
                    !spawn_only
                        || mask
                            .as_ref()
                            .is_none_or(|mask| mask.plausible_for_spawn(x, y))
                })
                .into_iter()
                .filter(|control| {
                    score(
                        &case.belief.map,
                        case.belief.residual_correction.as_ref(),
                        players,
                        control,
                    )
                    .is_some()
                        && score(case.truth, None, players, control).is_some()
                })
                .collect::<Vec<_>>()
            };
            let all = search(false);
            let spawn_only = if filtered { search(true) } else { all.clone() };
            (all, spawn_only)
        });
        stages.push(json!({
            "rays": wave.rays.len(), "segments": wave.segments, "index_entries": wave.indexed,
            "retained_bytes_estimate": wave.retained_bytes(),
            "unindexed_planet_rays": wave.unindexed_planet_rays,
            "dropped_planet_rays": wave.dropped_planet_rays,
            "wave_us": wave_us, "trace_us": trace_us, "index_us": index_us,
            "shortlist_us": shortlist_us, "confirm_us": confirm_us,
            "stage_shortlist_us": stage_shortlist_us, "stage_confirm_us": stage_confirm_us,
            "available_us": wave_us + shortlist_us + confirm_us,
            "shortlisted": shortlist.len(), "known_target_shortlist": shortlist,
            "controls_checked": checked.len(),
            "fit_hits": confirmed.len(), "oracle_hit_controls": oracle.keys().collect::<Vec<_>>(),
            "future_spawn_hit_controls": probe_hits.as_ref().map(|(all, _)| all),
            "future_spawn_mask_only_hit_controls": probe_hits.as_ref().map(|(_, spawn_only)| spawn_only),
            "choice": choice
        }));
    }
    json!({
        "arm": if filtered { "spawn_filtered" } else { "unfiltered" },
        "wave_backend": if tree.is_some() { "quadtree" } else { "direct" },
        "filter_setup_us": filter_setup_us,
        "stages": stages,
    })
}

fn launch(case: &Case<'_>, (_, speed, angle): Hit) -> ShotObservation {
    ShotObservation {
        player_id: case.own,
        velocity: f64::from(speed),
        angle_degrees: f64::from(angle) / 1000.0,
        points: vec![case.origin.clone()],
    }
}

fn closest_approach(
    case: &Case<'_>,
    control: Hit,
    contact_tick: usize,
    world: WorldParameters,
    radius: f64,
) -> Option<f64> {
    let target = case.players.iter().find(|(id, _)| *id == control.0)?.1;
    let blockers: Vec<_> = case
        .players
        .iter()
        .copied()
        .filter(|(id, _)| *id != control.0)
        .collect();
    // Continue through the target disk on the disclosed map. Read the
    // segment at the confirmed encounter and the following tick.
    let path = simulate_corrected_targeting_shot(
        case.truth,
        None,
        &launch(case, control),
        world,
        contact_tick + 2,
        &blockers,
        radius,
    )
    .ok()?;
    path.points
        .windows(2)
        .skip(contact_tick.saturating_sub(1))
        .map(|segment| {
            let start = point(&segment[0]);
            let end = point(&segment[1]);
            let (dx, dy) = (end.x - start.x, end.y - start.y);
            let squared = dx * dx + dy * dy;
            let fraction = if squared == 0.0 {
                0.0
            } else {
                (((target.x - start.x) * dx + (target.y - start.y) * dy) / squared).clamp(0.0, 1.0)
            };
            (start.x + dx * fraction - target.x).hypot(start.y + dy * fraction - target.y)
        })
        .min_by(f64::total_cmp)
}
