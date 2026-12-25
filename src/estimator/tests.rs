use super::*;
use crate::protocol::Planet;
use crate::simulation::{Termination, simulate_shot};
use fit::Fit;
use std::time::Duration;

/// Replay: one event, then the search work it owes.
trait ObserveSettled {
    fn observe_settled(&mut self, event: &ServerEvent, cancelled: &AtomicBool)
    -> Option<MapBelief>;
}

impl ObserveSettled for Estimator {
    fn observe_settled(
        &mut self,
        event: &ServerEvent,
        cancelled: &AtomicBool,
    ) -> Option<MapBelief> {
        let local = self.observe(event, cancelled)?;
        Some(self.settle(cancelled).unwrap_or(local))
    }
}

pub(super) fn planet(x: f64, y: f64, radius: f64) -> Planet {
    Planet {
        x,
        y,
        radius,
        mass: radius.powi(3) / 10.0,
    }
}

pub(super) fn world_of(planets: Vec<Planet>) -> PlanetMap {
    PlanetMap { planets }
}

/// A completed shot as the server would report it, simulated in `truth`.
pub(super) fn shot_in(
    truth: &PlanetMap,
    start: (f32, f32),
    angle: f64,
    velocity: f64,
) -> ServerEvent {
    let shot = ShotObservation {
        player_id: 1,
        angle_degrees: angle,
        velocity,
        points: vec![Point {
            x: start.0,
            y: start.1,
        }],
    };
    let path = simulate_shot(truth, &shot, WorldParameters::default(), 600).unwrap();
    ServerEvent::ShotFin {
        player_id: 1,
        angle,
        velocity,
        points: path.points,
    }
}

fn position(player_id: u32, x: f32, y: f32) -> ServerEvent {
    ServerEvent::PlayerPosition { player_id, x, y }
}

fn shot_of(event: &ServerEvent) -> ShotObservation {
    ShotObservation::try_from(event).unwrap()
}

fn rmse(map: &PlanetMap, event: &ServerEvent) -> f64 {
    shot_position_rmse(map, &shot_of(event), WorldParameters::default())
        .unwrap()
        .unwrap()
}

/// An estimator that knows one far-away player, so terminal points are classified as contacts.
fn estimator() -> (Estimator, AtomicBool) {
    let mut estimator = Estimator::default();
    let cancelled = AtomicBool::new(false);
    estimator.observe_settled(&position(9, 1800.0, 1000.0), &cancelled);
    (estimator, cancelled)
}

fn contact_truth() -> PlanetMap {
    world_of(vec![planet(500.0, 500.0, 30.0)])
}

/// Head-on path ending on the planet's surface.
fn contact_event() -> ServerEvent {
    let event = shot_in(&contact_truth(), (350.0, 500.0), 0.0, 4.0);
    let path = shot_of(&event);
    let truth_end = simulate_shot(&contact_truth(), &path, WorldParameters::default(), 600)
        .unwrap()
        .termination;
    assert_eq!(truth_end, Termination::PlanetCollision(0));
    event
}

// Acceptance 1: flat world.
#[test]
fn flat_world_keeps_no_planet() {
    let (mut estimator, cancelled) = estimator();
    let flat = world_of(vec![]);
    let mut belief = None;
    for (start, angle, velocity) in [
        ((300.0, 300.0), 20.0, 10.0),
        ((900.0, 800.0), 160.0, 12.0),
        ((1500.0, 500.0), 200.0, 9.0),
        ((600.0, 100.0), -30.0, 11.0),
    ] {
        belief = estimator.observe_settled(&shot_in(&flat, start, angle, velocity), &cancelled);
        let belief = belief.as_ref().unwrap();
        assert!(belief.map.planets.is_empty(), "{:?}", belief.map);
    }
    let belief = belief.unwrap();
    assert_eq!(
        belief.covariance_unavailable_reason,
        Some(CovarianceUnavailableReason::NoPlanets)
    );
    assert!(belief.parameter_covariance.is_none());
    assert_eq!(belief.unmatched_contacts, 0);
}

/// Deterministic roughly Gaussian values (sum of uniforms), standard deviation 1.
fn gaussian(state: &mut u64) -> f64 {
    ((0..12).map(|_| uniform(state)).sum::<f64>() - 6.0) as f64
}

/// A flat-world shot with independent Gaussian noise of standard deviation `sd` on every point.
fn noisy_flat_shot(state: &mut u64, sd: f64) -> ServerEvent {
    let start = (
        (200.0 + 1500.0 * uniform(state)) as f32,
        (150.0 + 700.0 * uniform(state)) as f32,
    );
    let ServerEvent::ShotFin {
        player_id,
        angle,
        velocity,
        mut points,
    } = shot_in(
        &world_of(vec![]),
        start,
        360.0 * uniform(state),
        6.0 + 8.0 * uniform(state),
    )
    else {
        unreachable!()
    };
    for point in points.iter_mut() {
        point.x += (sd * gaussian(state)) as f32;
        point.y += (sd * gaussian(state)) as f32;
    }
    ServerEvent::ShotFin {
        player_id,
        angle,
        velocity,
        points,
    }
}

// Acceptance 1: noise well above the f32 rounding of the data, but far below any real field
// effect, must not create a planet.
#[test]
fn flat_world_with_small_position_noise_keeps_no_planet() {
    let (mut estimator, cancelled) = estimator();
    let mut state = 4242u64;
    for _ in 0..4 {
        let event = noisy_flat_shot(&mut state, 1e-3);
        let belief = estimator.observe_settled(&event, &cancelled).unwrap();
        assert!(belief.map.planets.is_empty(), "{:?}", belief.map);
    }
}

// Acceptance 2: a planet learned from earlier shots predicts a later one better than flat.
#[test]
fn one_planet_world_beats_flat_on_a_held_out_shot() {
    let truth = world_of(vec![planet(900.0, 500.0, 30.0)]);
    let (mut estimator, cancelled) = estimator();
    let training = [
        shot_in(&truth, (500.0, 380.0), 0.0, 10.0),
        shot_in(&truth, (900.0, 150.0), 90.0, 8.0),
    ];
    let held_out = shot_in(&truth, (400.0, 700.0), 15.0, 11.0);
    let mut belief = None;
    for event in &training {
        belief = estimator.observe_settled(event, &cancelled);
    }
    let belief = belief.unwrap();
    assert_eq!(belief.map.planets.len(), 1, "{:?}", belief);
    let learned = rmse(&belief.map, &held_out);
    let flat = rmse(&world_of(vec![]), &held_out);
    assert!(learned < flat / 2.0, "learned={learned} flat={flat}");
}

pub(super) fn shot_with_contact(event: &ServerEvent, players: &[Point]) -> Shot {
    let obs = shot_of(event);
    let contact = contacts::classify(&obs.points, players, WorldParameters::default());
    Shot::new(obs, contact, WorldParameters::default())
}

fn center_error(theta: &[f64; 3]) -> f64 {
    (theta[0] - 500.0).hypot(theta[1] - 500.0)
}

// A hit's trajectory alone identifies the planet; the contact refines it without overriding it.
#[test]
fn trajectory_alone_recovers_a_hit_and_the_contact_refines_it() {
    let cancelled = AtomicBool::new(false);
    let event = contact_event();
    let shots = [shot_with_contact(
        &event,
        &[Point {
            x: 1800.0,
            y: 1000.0,
        }],
    )];
    assert!(shots[0].contact.is_some());
    let fit = |use_contacts| {
        Fit::new(
            &shots,
            WorldParameters::default(),
            &cancelled,
            use_contacts,
            Vec::new(),
        )
    };
    // Start well off the truth (28 units, 5 radius units).
    let start = [[520.0, 480.0, 35.0]];
    let (alone, _) = fit(false).refine(&start, &fit::Budget::UNLIMITED).unwrap();
    let (joint, _) = fit(true).refine(&alone, &fit::Budget::UNLIMITED).unwrap();
    assert!(
        center_error(&alone[0]) < 0.5 && (alone[0][2] - 30.0).abs() < 0.5,
        "{alone:?}"
    );
    assert!(
        center_error(&joint[0]) < 1.0 && (joint[0][2] - 30.0).abs() < 0.5,
        "{joint:?}"
    );
    // The contact moves the fit by far less than a unit, and its information only adds.
    assert!((alone[0][0] - joint[0][0]).hypot(alone[0][1] - joint[0][1]) < 1.0);
    let sd = |use_contacts, theta: &[[f64; 3]]| {
        let covariance = fit(use_contacts)
            .evidence(theta, 1)
            .unwrap()
            .covariance
            .expect("a hit is identified");
        (0..3)
            .map(|i| covariance[(i, i)].sqrt())
            .collect::<Vec<_>>()
    };
    let (alone_sd, joint_sd) = (sd(false, &alone), sd(true, &joint));
    assert!(
        alone_sd.iter().all(|s| *s < 2.0),
        "trajectory alone is already tight: {alone_sd:?}"
    );
    assert!(
        joint_sd.iter().zip(&alone_sd).all(|(j, a)| *j <= *a * 1.01),
        "{joint_sd:?} vs {alone_sd:?}"
    );
}

/// After one path the model-error scale is the prequential estimate against the flat map, which
/// counts the planet's own field as error of a map with unseen planets (P13): the planet is found
/// near its true place, and the covariance is wider than the floor alone would give and covers
/// the error.
#[test]
fn a_hit_is_recovered_from_one_path_through_the_estimator() {
    let (mut estimator, cancelled) = estimator();
    let event = contact_event();
    let belief = estimator
        .observe_settled(&event, &cancelled)
        .expect("planet from a hit");
    assert_eq!(belief.map.planets.len(), 1);
    let planet = &belief.map.planets[0];
    assert!((planet.mass - planet.radius.powi(3) / 10.0).abs() < 1e-9);
    let error = (planet.x - 500.0).hypot(planet.y - 500.0);
    assert!(error < 2.0, "{planet:?}");
    assert!((planet.radius - 30.0).abs() < 1.0, "{planet:?}");
    assert_eq!(belief.unmatched_contacts, 0);
    assert_eq!(belief.contact_points().len(), 1);
    let covariance = belief.parameter_covariance.as_ref().expect("identified");
    let sd = covariance[(0, 0)].sqrt().max(covariance[(1, 1)].sqrt());
    assert!(sd < 10.0 && error < 3.0 * sd, "error {error} sd {sd}");
    let learned = rmse(&belief.map, &event);
    let flat = rmse(&world_of(vec![]), &event);
    assert!(learned < flat / 10.0, "learned={learned} flat={flat}");
    // Duplicates add nothing; a map reset forgets everything.
    assert!(estimator.observe_settled(&event, &cancelled).is_none());
    assert_eq!(estimator.shots.len(), 1);
    estimator.reset();
    assert!(estimator.belief().is_none() && estimator.shots.is_empty());
}

fn hit_from(start: (f32, f32), angle: f64) -> ServerEvent {
    shot_in(&contact_truth(), start, angle, 4.0)
}

#[test]
fn contacts_from_several_directions_give_one_sharper_planet() {
    let (mut estimator, cancelled) = estimator();
    let mut errors = Vec::new();
    for (start, angle) in [
        ((350.0, 500.0), 0.0),
        ((500.0, 650.0), 90.0),
        ((650.0, 500.0), 180.0),
    ] {
        let belief = estimator
            .observe_settled(&hit_from(start, angle), &cancelled)
            .unwrap();
        // Never several planets for one body, however many overlapping contacts arrive.
        assert_eq!(belief.map.planets.len(), 1, "{:?}", belief.map);
        let planet = &belief.map.planets[0];
        errors.push((planet.x - 500.0).hypot(planet.y - 500.0));
        assert!((planet.radius - 30.0).abs() < 1.0, "{planet:?}");
    }
    assert!(errors.iter().all(|e| *e < 2.0), "{errors:?}");
    let belief = estimator.belief().unwrap();
    assert_eq!(belief.contact_points().len(), 3);
    assert_eq!(belief.unmatched_contacts, 0);
}

#[test]
fn a_curved_flyby_does_not_contradict_the_planet() {
    let (mut estimator, cancelled) = estimator();
    estimator
        .observe_settled(&contact_event(), &cancelled)
        .unwrap();
    // Passes 100 units above the centre and bends toward it; the chord of its samples stays
    // outside the disk but the path is curved.
    let flyby = shot_in(&contact_truth(), (300.0, 400.0), 0.0, 6.0);
    let belief = estimator.observe_settled(&flyby, &cancelled).unwrap();
    assert_eq!(belief.map.planets.len(), 1);
    let planet = &belief.map.planets[0];
    assert!(
        (planet.x - 500.0).hypot(planet.y - 500.0) < 1.0,
        "{planet:?}"
    );
}

// Later free space through the supposed planet must not leave a planet whose disk contains
// observed regular samples.
#[test]
fn later_free_space_never_leaves_a_planet_containing_observed_samples() {
    let (mut estimator, cancelled) = estimator();
    estimator
        .observe_settled(&contact_event(), &cancelled)
        .unwrap();
    let through = shot_in(&world_of(vec![]), (300.0, 500.0), 0.0, 6.0);
    let belief = estimator.observe_settled(&through, &cancelled).unwrap();
    for shot in &estimator.shots {
        let regular = &shot.obs.points[..shot.obs.points.len() - 1];
        for planet in &belief.map.planets {
            assert!(
                regular.iter().all(|p| {
                    (f64::from(p.x) - planet.x).hypot(f64::from(p.y) - planet.y) >= planet.radius
                }),
                "{planet:?} contains an observed sample"
            );
        }
    }
}

#[test]
fn constant_acceleration_contact_is_kept_as_a_contact_but_creates_no_planet() {
    let (mut estimator, cancelled) = estimator();
    let points = (0..10)
        .map(|i| Point {
            x: 500.0 + i as f32,
            y: 500.0,
        })
        .collect::<Vec<_>>();
    let event = ServerEvent::ShotFin {
        player_id: 1,
        angle: 0.0,
        velocity: 1.0,
        points: points.clone(),
    };
    let belief = estimator.observe_settled(&event, &cancelled).unwrap();
    assert!(belief.map.planets.is_empty());
    assert_eq!(
        belief.contact_points(),
        vec![points.last().unwrap().clone()]
    );
    assert_eq!(belief.unmatched_contacts, 1);
}

#[test]
fn a_contact_outside_the_battlefield_cannot_create_a_planet_there() {
    let (mut estimator, cancelled) = estimator();
    // Flat flight out of the battlefield, stopping inside the world margin at x = -300.
    let leaving = prefix(&shot_in(&world_of(vec![]), (100.0, 500.0), 180.0, 10.0), 41);
    let belief = estimator.observe_settled(&leaving, &cancelled).unwrap();
    let world = WorldParameters::default();
    assert!(belief.map.planets.iter().all(|p| {
        p.x >= p.radius
            && p.y >= p.radius
            && p.x <= world.battlefield_width - p.radius
            && p.y <= world.battlefield_height - p.radius
    }));
    assert!(belief.map.planets.is_empty());
    assert_eq!(belief.contact_points().len(), 1);
}

#[test]
fn contacts_are_classified_with_the_players_known_at_each_shot() {
    let mut estimator = Estimator::default();
    let cancelled = AtomicBool::new(false);
    let flat = world_of(vec![]);
    let first = prefix(&shot_in(&flat, (300.0, 300.0), 0.0, 10.0), 41);
    let second = prefix(&shot_in(&flat, (300.0, 500.0), 0.0, 10.0), 41);
    let end = |event: &ServerEvent| shot_of(event).points.last().unwrap().clone();
    let events = vec![
        position(1, 100.0, 100.0),
        position(2, end(&first).x, end(&first).y),
        first.clone(),
        position(2, 1500.0, 1000.0),
        second.clone(),
    ];
    let belief = estimator.observe_batch(&events, &cancelled).unwrap();
    assert_eq!(estimator.shots.len(), 2);
    // The first ended on a known player; only the second is a possible contact.
    assert_eq!(belief.contact_points(), vec![end(&second)]);
}

#[test]
fn player_positions_survive_a_map_reset_for_contact_classification() {
    // The server sends a player's new position just before that player's Planets event.
    let mut estimator = Estimator::default();
    let cancelled = AtomicBool::new(false);
    let ended_on_player = prefix(&shot_in(&world_of(vec![]), (300.0, 300.0), 0.0, 10.0), 41);
    let end = shot_of(&ended_on_player).points.last().unwrap().clone();
    estimator.observe_settled(&position(2, end.x, end.y), &cancelled);
    estimator.reset();
    estimator.observe_settled(&position(1, 100.0, 100.0), &cancelled);
    let belief = estimator
        .observe_settled(&ended_on_player, &cancelled)
        .unwrap();
    assert!(belief.contact_points().is_empty());
    assert!(belief.map.planets.is_empty());
}

#[test]
fn unknown_players_and_the_world_margin_create_no_contact() {
    let flat = world_of(vec![]);
    let cancelled = AtomicBool::new(false);
    let near_end = prefix(&shot_in(&flat, (300.0, 300.0), 0.0, 10.0), 41);
    // No player known: a player hit cannot be ruled out.
    let mut unknown = Estimator::default();
    assert!(
        unknown
            .observe_settled(&near_end, &cancelled)
            .unwrap()
            .contact_points()
            .is_empty()
    );
    // Ended at the world margin.
    let (mut estimator, cancelled) = estimator();
    let margin = shot_in(&flat, (300.0, 300.0), 0.0, 10.0);
    let belief = estimator.observe_settled(&margin, &cancelled).unwrap();
    assert!(
        belief.contact_points().is_empty(),
        "{:?}",
        belief.contact_points()
    );
}

#[test]
fn a_planets_event_forgets_earlier_evidence_inside_a_batch() {
    let (mut estimator, cancelled) = estimator();
    estimator
        .observe_settled(&contact_event(), &cancelled)
        .unwrap();
    assert_eq!(estimator.shots.len(), 1);
    let flat_shot = shot_in(&world_of(vec![]), (200.0, 400.0), 0.0, 8.0);
    estimator.observe_batch(
        &[ServerEvent::Planets { planets: vec![] }, flat_shot],
        &cancelled,
    );
    assert_eq!(estimator.shots.len(), 1);
    assert!(estimator.belief().unwrap().map.planets.is_empty());
    assert!(estimator.search.theta.is_empty());
}

#[test]
fn cancellation_returns_no_belief() {
    let (mut estimator, _) = estimator();
    let cancelled = AtomicBool::new(true);
    assert!(
        estimator
            .observe_settled(&contact_event(), &cancelled)
            .is_none()
    );
}

// The contact term is a proper robust likelihood: zero on the penetration allowance, growing
// monotonically with the distance from it on either side, and flat at the unexplained cost far
// away (no pull and no push: before, it rose to 15 units and fell back to zero at 40, pushing
// planets away from contacts in between). The flat map pays the unexplained cost per contact.
#[test]
fn a_contact_costs_more_the_farther_it_lies_from_the_surface_up_to_a_bound() {
    let (allowance, cap) = (0.6, fit::unexplained_contact());
    assert!(fit::contact_residual(-allowance / 2.0, allowance).abs() < 1e-6);
    assert!(
        fit::contact_residual(-0.1, allowance).abs() < 1.0,
        "inside the allowance"
    );
    let mut last = 0.0;
    for step in 1..=400 {
        let d = step as f64 * 0.05;
        let (outside, inside) = (
            fit::contact_residual(d, allowance),
            fit::contact_residual(-allowance - d, allowance),
        );
        assert!(outside > 0.0 && inside < 0.0);
        assert!(
            outside >= last - 1e-9 && outside <= cap + 1e-9,
            "{d}: {outside}"
        );
        assert!(
            (inside + outside).abs() < 1e-6,
            "symmetric about the allowance"
        );
        last = outside;
    }
    assert!(fit::contact_residual(0.5, allowance) > 0.5 * cap);
    assert!((fit::contact_residual(20.0, allowance) - cap).abs() < 1e-6);
    let (truth, event) = (contact_truth(), contact_event());
    let shots = [shot_with_contact(&event, &[Point { x: 0.0, y: 0.0 }])];
    let cancelled = AtomicBool::new(false);
    let joint = Fit::new(&shots, WorldParameters::default(), &cancelled, true, vec![]);
    let trajectory = Fit::new(
        &shots,
        WorldParameters::default(),
        &cancelled,
        false,
        vec![],
    );
    let flat = joint.chi2(&[]).unwrap() - trajectory.chi2(&[]).unwrap();
    assert!((flat - cap * cap).abs() < 1e-3, "{flat}");
    let on = fit::theta_of(&truth.planets[0]);
    let on_surface = joint.chi2(&[on]).unwrap() - trajectory.chi2(&[on]).unwrap();
    assert!(on_surface < 1.0, "{on_surface}");
}

// Two separate hits are two planets, and each contact is explained by its own planet's surface.
#[test]
fn separate_hits_give_separate_planets_with_no_unmatched_contact() {
    let truth = world_of(vec![
        planet(500.0, 500.0, 30.0),
        planet(1200.0, 700.0, 30.0),
    ]);
    let (mut estimator, cancelled) = estimator();
    estimator
        .observe_settled(&shot_in(&truth, (350.0, 500.0), 0.0, 4.0), &cancelled)
        .unwrap();
    let belief = estimator
        .observe_settled(&shot_in(&truth, (1050.0, 700.0), 0.0, 4.0), &cancelled)
        .unwrap();
    assert_eq!(belief.map.planets.len(), 2, "{:?}", belief.map);
    assert_eq!(belief.contact_points().len(), 2);
    assert_eq!(belief.unmatched_contacts, 0);
}

/// A shot cut after `samples` ticks, as if it had ended in free flight (no known players, so no
/// contact is inferred from its terminal point).
fn prefix(event: &ServerEvent, samples: usize) -> ServerEvent {
    let ServerEvent::ShotFin {
        player_id,
        angle,
        velocity,
        points,
    } = event
    else {
        unreachable!()
    };
    ServerEvent::ShotFin {
        player_id: *player_id,
        angle: *angle,
        velocity: *velocity,
        points: points[..samples].to_vec(),
    }
}

fn good_shot() -> ServerEvent {
    shot_in(&world_of(vec![]), (300.0, 300.0), 20.0, 10.0)
}

#[test]
fn non_finite_shots_are_ignored_without_panicking() {
    let (mut estimator, cancelled) = estimator();
    let ServerEvent::ShotFin {
        player_id,
        angle,
        velocity,
        mut points,
    } = good_shot()
    else {
        unreachable!()
    };
    points[3].x = f32::NAN;
    let bad = ServerEvent::ShotFin {
        player_id,
        angle,
        velocity,
        points,
    };
    assert!(estimator.observe_settled(&bad, &cancelled).is_none());
    assert!(estimator.shots.is_empty());
    let belief = estimator.observe_settled(&good_shot(), &cancelled).unwrap();
    assert!(belief.map.planets.is_empty());
    // Not computed live (P18): absent means unavailable.
    assert!(belief.model_position_rmse.is_none());
}

// The covariance is the posterior under the Gaussian prior, so it always exists; a planet at a
// bound (no trustworthy Gaussian approximation) or one the data barely see is marked, and does
// not take the covariance of the other planets with it.
#[test]
fn every_planet_gets_a_covariance_and_its_identifiability() {
    use crate::estimator::Identifiability::*;
    let cancelled = AtomicBool::new(false);
    let evidence_with = |planets: Vec<Planet>, extra: Option<[f64; 3]>| {
        let truth = world_of(planets.clone());
        let shots = [
            shot_in(&truth, (500.0, 380.0), 0.0, 10.0),
            shot_in(&truth, (900.0, 150.0), 90.0, 8.0),
        ]
        .map(|event| Shot::new(shot_of(&event), None, WorldParameters::default()));
        let mut theta: Vec<[f64; 3]> = planets.iter().map(fit::theta_of).collect();
        theta.extend(extra);
        Fit::new(
            &shots,
            WorldParameters::default(),
            &cancelled,
            false,
            Vec::new(),
        )
        .evidence(&theta, 1)
        .unwrap()
    };
    let evidence_at = |planets| evidence_with(planets, None);
    let sd =
        |evidence: &fit::Evidence, i: usize| evidence.covariance.as_ref().unwrap()[(i, i)].sqrt();
    let interior = evidence_at(vec![planet(900.0, 500.0, 30.0)]);
    assert_eq!(interior.identifiability, vec![Identified]);
    assert!(sd(&interior, 0) < 5.0, "{}", sd(&interior, 0));
    for radius in [20.0, 40.0] {
        let at_bound = evidence_at(vec![planet(900.0, 500.0, radius)]);
        assert_eq!(at_bound.identifiability, vec![AtBound], "{radius}");
        assert!(at_bound.covariance.is_some());
    }
    // A second planet at the bound (before: no covariance for any planet) leaves the first
    // identified with a tight covariance.
    let both = evidence_at(vec![planet(900.0, 500.0, 30.0), planet(200.0, 940.0, 40.0)]);
    assert_eq!(both.identifiability, vec![Identified, AtBound]);
    assert!((0..3).all(|i| sd(&both, i) < 5.0));
    // A small planet far from both paths: the data barely constrain it, its sds stay wide.
    let far = evidence_with(
        vec![planet(900.0, 500.0, 30.0)],
        Some([1500.0, 900.0, 25.0]),
    );
    assert_eq!(far.identifiability, vec![Identified, PriorDominated]);
}

/// Deterministic uniform values in `[0, 1)`.
fn uniform(state: &mut u64) -> f64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*state >> 11) as f64 / (1u64 << 53) as f64
}

// Measurement, not a gate: how often K=1 recovers a real planet (centre within 5 units, radius
// within 2) from contact-free paths. Run with
// `cargo test recovery_rate -- --ignored --nocapture`.
#[test]
#[ignore]
fn recovery_rate_of_one_planet_worlds() {
    let mut state = 12345u64;
    for (label, aimed, shot_count) in [
        ("aimed past the planet, 4 shots", true, 4),
        ("blind, 4 shots", false, 4),
        ("aimed past the planet, 1 shot", true, 1),
        ("blind, 1 shot", false, 1),
    ] {
        let (mut recovered, mut chosen, worlds) = (0, 0, 30);
        for _ in 0..worlds {
            let radius = 20.0 + 20.0 * uniform(&mut state);
            let center = (
                300.0 + 1400.0 * uniform(&mut state),
                200.0 + 600.0 * uniform(&mut state),
            );
            let truth = world_of(vec![planet(center.0, center.1, radius)]);
            let mut estimator = Estimator::default();
            let cancelled = AtomicBool::new(false);
            let mut belief = None;
            for _ in 0..shot_count {
                let start = (
                    100.0 + 1700.0 * uniform(&mut state),
                    100.0 + 800.0 * uniform(&mut state),
                );
                let target = if aimed {
                    // Pass 50-200 units beside the planet.
                    let side = 50.0 + 150.0 * uniform(&mut state);
                    let around = std::f64::consts::TAU * uniform(&mut state);
                    (
                        center.0 + side * around.cos(),
                        center.1 + side * around.sin(),
                    )
                } else {
                    (
                        100.0 + 1700.0 * uniform(&mut state),
                        100.0 + 800.0 * uniform(&mut state),
                    )
                };
                let angle = (-(target.1 - f64::from(start.1)))
                    .atan2(target.0 - f64::from(start.0))
                    .to_degrees();
                let velocity = 8.0 + 4.0 * uniform(&mut state);
                let event = shot_in(&truth, (start.0 as f32, start.1 as f32), angle, velocity);
                belief = estimator.observe_settled(&event, &cancelled).or(belief);
            }
            if let Some(found) = belief.and_then(|b| b.map.planets.first().cloned()) {
                chosen += 1;
                if (found.x - center.0).hypot(found.y - center.1) < 5.0
                    && (found.radius - radius).abs() < 2.0
                {
                    recovered += 1;
                }
            }
        }
        println!(
            "recovery [{label}]: planet chosen {chosen}/{worlds}, recovered {recovered}/{worlds}"
        );
    }
}

// The optimizer leaves its last trial step as the parameters when the deadline interrupts it; the
// refit returns the best point it evaluated instead. This sweep is a smoke test: the interrupted
// trial is rarely worse than the *start*, so it does not by itself fail without the fix.
#[test]
fn a_deadline_never_leaves_a_refit_worse_than_its_start() {
    let cancelled = AtomicBool::new(false);
    let truth = world_of(vec![
        planet(500.0, 500.0, 30.0),
        planet(1200.0, 700.0, 30.0),
    ]);
    let shots: Vec<Shot> = [
        ((350.0, 500.0), 0.0),
        ((1050.0, 700.0), 0.0),
        ((900.0, 600.0), 150.0),
        ((300.0, 900.0), 20.0),
    ]
    .iter()
    .map(|(start, angle)| shot_with_contact(&shot_in(&truth, *start, *angle, 6.0), &[]))
    .collect();
    let start = [[520.0, 480.0, 35.0], [1180.0, 720.0, 26.0]];
    for micros in (0..12_000).step_by(600) {
        let fit = Fit::new(
            &shots,
            WorldParameters::default(),
            &cancelled,
            false,
            Vec::new(),
        )
        .with_deadline(Instant::now() + Duration::from_micros(micros));
        let (theta, chi2) = fit.refine(&start, &fit::Budget::UNLIMITED).unwrap();
        let before = fit.chi2(&start).unwrap();
        assert!(
            chi2 <= before * (1.0 + 1e-9),
            "{micros} us: {chi2} after, {before} before ({theta:?})"
        );
    }
}

fn three_planet_events() -> Vec<ServerEvent> {
    let truth = world_of(vec![
        planet(500.0, 500.0, 30.0),
        planet(1200.0, 700.0, 30.0),
        planet(900.0, 200.0, 25.0),
    ]);
    [
        ((350.0, 500.0), 0.0),
        ((1050.0, 700.0), 0.0),
        ((900.0, 400.0), 90.0),
    ]
    .iter()
    .map(|(start, angle)| shot_in(&truth, *start, *angle, 6.0))
    .collect()
}

// The planet cap and the slice limits are reported, and a belief is published either way.
#[test]
fn planet_cap_and_slice_limits_are_reported() {
    let truth = world_of(vec![
        planet(500.0, 500.0, 30.0),
        planet(1200.0, 700.0, 30.0),
    ]);
    let events = [
        shot_in(&truth, (350.0, 500.0), 0.0, 4.0),
        shot_in(&truth, (1050.0, 700.0), 0.0, 4.0),
    ];
    let (mut capped, cancelled) = estimator();
    capped.settings.max_planets = 1;
    let belief = events
        .iter()
        .filter_map(|event| capped.observe_settled(event, &cancelled))
        .last()
        .unwrap();
    assert_eq!(belief.map.planets.len(), 1);
    assert_eq!(belief.search_limit, Some(SearchLimit::PlanetCap));

    // Right after a path the slices are still owed; with no time per slice none gets anywhere.
    let (mut hurried, cancelled) = estimator();
    hurried.settings.slice_ceiling = Some(Duration::ZERO);
    let belief = hurried.observe(&events[0], &cancelled).unwrap();
    assert_eq!(belief.search_limit, Some(SearchLimit::WorkBudget));
    let belief = hurried.settle(&cancelled).unwrap();
    assert_eq!(belief.search_limit, Some(SearchLimit::TimeBudget));

    let (mut free, cancelled) = estimator();
    free.settings.slices_per_path = 50;
    let belief = free.observe_settled(&events[0], &cancelled).unwrap();
    assert_eq!(belief.search_limit, None);
    assert_eq!(belief.map.planets.len(), 1);
}

// The slice limit is a work count: the belief and the work done do not depend on the clock or on
// how many threads share the work.
#[test]
fn the_slice_limit_gives_the_same_belief_whatever_the_load() {
    let events = three_planet_events();
    let run = |threads: usize| {
        let (mut estimator, cancelled) = estimator();
        estimator.settings.slice_evaluations = 100;
        estimator.settings.slice_ceiling = None;
        estimator.settings.threads = threads;
        let mut work = 0;
        let mut belief = None;
        for event in &events {
            belief = estimator.observe_settled(event, &cancelled);
            work += estimator.last_report().unwrap().evaluations;
        }
        (belief.unwrap(), work)
    };
    let (first, work) = run(1);
    for threads in [1, 4] {
        let (again, again_work) = run(threads);
        assert_eq!(again.map.planets, first.map.planets, "{threads} threads");
        assert_eq!(again_work, work);
    }
}

// A pre-empted step does no work and spends no slice, so the work resumes exactly; a slice
// pre-empted while it runs stops promptly, keeps its state and publishes nothing.
#[test]
fn a_preempted_step_keeps_its_work_for_the_next_one() {
    let events = three_planet_events();
    let run = |preempt_first: bool| {
        let (mut estimator, cancelled) = estimator();
        estimator.settings.slice_ceiling = None;
        let mut belief = None;
        for event in &events {
            belief = estimator.observe(event, &cancelled).or(belief);
            if preempt_first {
                let summary = estimator.summary();
                assert!(
                    estimator
                        .step_until(&cancelled, &AtomicBool::new(true))
                        .is_none()
                );
                assert_eq!(estimator.summary(), summary);
            }
            belief = estimator.settle(&cancelled).or(belief);
        }
        belief.unwrap()
    };
    assert_eq!(run(true).map.planets, run(false).map.planets);

    // Inside a fit the flag stops the solver at its next evaluation, keeping the best point.
    let shots: Vec<Shot> = events
        .iter()
        .map(|event| shot_with_contact(event, &[]))
        .collect();
    let (never, set) = (AtomicBool::new(false), AtomicBool::new(true));
    let start = [[520.0, 480.0, 35.0]];
    let far = Instant::now() + Duration::from_secs(3600);
    let fit = |preempt| {
        Fit::new(&shots, WorldParameters::default(), &never, false, vec![])
            .with_cut(far, preempt)
            .refine(&start, &fit::Budget::UNLIMITED)
            .unwrap()
            .0[0]
    };
    let stopped = fit(&set);
    assert!(
        stopped
            .iter()
            .zip(start[0])
            .all(|(a, b)| (a - b).abs() < 1e-6)
    );
    assert!(fit(&never) != stopped);
}

// Under either schedule, a due refit eventually takes priority over remaining search slices.
#[test]
fn a_starved_full_row_refit_goes_before_the_slices() {
    let truth = world_of(vec![planet(800.0, 500.0, 30.0)]);
    let events: Vec<ServerEvent> = (0..8)
        .map(|i| {
            shot_in(
                &truth,
                (300.0 + 40.0 * i as f32, 200.0),
                30.0 + 5.0 * i as f64,
                6.0,
            )
        })
        .collect();
    for pressure in [false, true] {
        let (mut estimator, cancelled) = estimator();
        estimator.settings.slice_ceiling = None;
        let polished = |belief: Option<MapBelief>| {
            belief.is_some_and(|b| {
                b.covariance_unavailable_reason != Some(CovarianceUnavailableReason::NotComputed)
            })
        };
        estimator.observe(&events[0], &cancelled).unwrap();
        assert!(!polished(estimator.step(&cancelled)), "a slice first");
        for event in &events[1..] {
            estimator.observe(event, &cancelled).unwrap();
        }
        assert!(estimator.slices_left > 0 && !estimator.search.idle());
        if pressure {
            let never = AtomicBool::new(false);
            assert!(!polished(
                estimator.step_with_pressure(&cancelled, &never, true)
            ));
            assert!(estimator.polish_due);
            estimator.paths_since_polish = 32;
            assert!(estimator.slices_left > 0 && !estimator.search.idle());
        }
        assert!(
            polished(estimator.step_with_pressure(&cancelled, &AtomicBool::new(false), pressure)),
            "the starved refit first"
        );
        assert!(
            !polished(estimator.step(&cancelled)),
            "then the slices again"
        );
    }
}

// A full-row refit cut by its wall ceiling publishes nothing and continues at the next step
// where it stopped (each step makes one evaluation at least, so `settle` ends): cut at every
// evaluation, it publishes the map of an uncut refit, with no work wasted. A map reset drops it.
#[test]
fn a_refit_cut_at_every_evaluation_publishes_the_uncut_map() {
    let events = three_planet_events();
    let run = |ceiling: Option<Duration>| {
        let (mut estimator, cancelled) = estimator();
        estimator.settings.slice_ceiling = None;
        for event in &events[..2] {
            estimator.observe_settled(event, &cancelled);
        }
        assert!(!estimator.search.theta.is_empty());
        estimator.observe(&events[2], &cancelled).unwrap();
        // Only the refit is left (no slices), with the ceiling under test.
        estimator.slices_left = 0;
        estimator.settings.slice_ceiling = ceiling;
        let before = estimator.polish_work();
        let mut steps = 0;
        let mut published = None;
        while estimator.search_pending() {
            published = estimator.step(&cancelled).or(published);
            steps += 1;
        }
        let work = estimator.polish_work();
        assert_eq!(work.completed, before.completed + 1);
        assert_eq!(work.wasted_evaluations, 0);
        (published.unwrap(), steps, estimator)
    };
    let (uncut, one, _) = run(None);
    let (cut, steps, mut estimator) = run(Some(Duration::ZERO));
    assert_eq!(one, 1);
    assert!(steps > 5, "{steps} steps");
    assert_eq!(cut.map, uncut.map);
    assert!(cut.parameter_covariance.is_some());
    // Cut again after a new path, then a map reset: nothing of the refit survives.
    let cancelled = AtomicBool::new(false);
    estimator
        .observe(
            &shot_in(&contact_truth(), (300.0, 900.0), 20.0, 6.0),
            &cancelled,
        )
        .unwrap();
    estimator.slices_left = 0;
    estimator.step(&cancelled);
    assert!(
        estimator
            .polish
            .as_ref()
            .is_some_and(|p| !p.refinement.finished())
    );
    estimator.reset();
    assert!(estimator.polish.is_none() && !estimator.polish_due);
    assert_eq!(estimator.polish_work(), PolishWork::default());
}

// A refit that ran but could not factor its posterior says so, never `not_computed`.
#[test]
fn a_failed_factorization_has_its_own_reason() {
    let (mut estimator, _) = estimator();
    let theta = [[500.0, 500.0, 30.0]];
    let polished = estimator.publish(&theta, None, true);
    assert_eq!(
        polished.covariance_unavailable_reason,
        Some(CovarianceUnavailableReason::FactorizationFailed)
    );
    let unpolished = estimator.publish(&theta, None, false);
    assert_eq!(
        unpolished.covariance_unavailable_reason,
        Some(CovarianceUnavailableReason::NotComputed)
    );
}

// A slice exits promptly when cancelled, and a reset drops the pending work.
#[test]
fn a_cancelled_slice_stops_and_a_reset_drops_pending_work() {
    let (mut estimator, cancelled) = estimator();
    estimator
        .observe(&three_planet_events()[0], &cancelled)
        .unwrap();
    assert!(estimator.search_pending());
    let stop = AtomicBool::new(true);
    let started = Instant::now();
    estimator.settle(&stop);
    assert!(started.elapsed() < Duration::from_secs(5));
    estimator.reset();
    assert!(!estimator.search_pending() && estimator.belief().is_none());
}

// A part that exceeds its wall-clock ceiling is named in the report and fails loudly on demand;
// parts without a ceiling and runs within their ceilings report nothing.
#[test]
fn an_exceeded_part_ceiling_is_reported_by_name() {
    let events = three_planet_events();
    let (mut generous, cancelled) = estimator();
    generous.settings.max_planets = 2;
    generous
        .settings
        .ceilings
        .0
        .insert(Part::WindowBuild, Duration::from_secs(60));
    generous.observe_batch(&events, &cancelled).unwrap();
    generous.settle(&cancelled);
    let report = generous.last_report().unwrap();
    assert!(report.violations.is_empty());
    report.assert_within_ceilings();
    assert!(report.part(Part::WindowBuild).unwrap().calls == 3);
    for part in [Part::JacobianEval, Part::LmSolve, Part::BirthJoint] {
        assert!(report.part(part).is_some_and(|p| p.calls > 0), "{part:?}");
    }

    let (mut hurried, cancelled) = estimator();
    hurried
        .settings
        .ceilings
        .0
        .insert(Part::Evidence, Duration::from_nanos(1));
    hurried.observe_batch(&events, &cancelled).unwrap();
    hurried.settle(&cancelled);
    let report = hurried.last_report().unwrap();
    assert_eq!(
        report.violations.iter().map(|v| v.part).collect::<Vec<_>>(),
        vec![Part::Evidence]
    );
    let message = std::panic::catch_unwind(|| report.assert_within_ceilings())
        .unwrap_err()
        .downcast::<String>()
        .unwrap();
    assert!(message.contains("evidence"), "{message}");
}

// The analytic Jacobian matches finite differences of the residual (window rows, interior-sample
// penalties and contacts), and splitting an evaluation over threads changes no bit.
#[test]
fn the_jacobian_matches_finite_differences_and_threads_change_nothing() {
    let cancelled = AtomicBool::new(false);
    let truth = world_of(vec![
        planet(500.0, 500.0, 30.0),
        planet(1200.0, 700.0, 28.0),
        planet(900.0, 250.0, 25.0),
    ]);
    let shots: Vec<Shot> = [
        ((350.0, 500.0), 0.0),
        ((1050.0, 700.0), 0.0),
        ((900.0, 450.0), 90.0),
    ]
    .iter()
    .map(|(start, angle)| {
        shot_with_contact(
            &shot_in(&truth, *start, *angle, 6.0),
            &[Point { x: 1.0, y: 1.0 }],
        )
    })
    .collect();
    let fit = Fit::new(&shots, WorldParameters::default(), &cancelled, true, vec![]);
    let theta = [
        [505.0, 497.0, 30.5],
        [1195.0, 703.0, 27.0],
        [905.0, 255.0, 25.5],
    ];
    let (residual, jacobian) = fit.evaluate(&theta, true, 1).unwrap();
    let jacobian = jacobian.unwrap();
    for threads in [2, 3, 8] {
        let (r, j) = fit.evaluate(&theta, true, threads).unwrap();
        assert!(r == residual && j.unwrap() == jacobian, "{threads} threads");
    }
    let h = 1e-5;
    for column in 0..9 {
        let at = |sign: f64| {
            let mut moved = theta;
            moved[column / 3][column % 3] += sign * h;
            fit.evaluate(&moved, false, 1).unwrap().0
        };
        let numeric = (at(1.0) - at(-1.0)) / (2.0 * h);
        let scale = numeric.amax().max(1e-9);
        let error = (numeric - jacobian.column(column)).amax();
        assert!(error < 1e-3 * scale, "column {column}: {error} vs {scale}");
    }
}

// The count-limit rule: enough recent polished maps at the cap with a planet-sized residual.
#[test]
fn the_count_limit_rule_needs_three_of_the_last_five_large_residuals() {
    let large = Some(2.0 * COUNT_LIMIT_ACCELERATION);
    let small = Some(0.5 * COUNT_LIMIT_ACCELERATION);
    assert!(!count_limited(&[]));
    assert!(!count_limited(&[large, large, small, None, small]));
    assert!(count_limited(&[large, small, large, None, large]));
    // Not computed (gated) counts as below the threshold, never as evidence.
    assert!(!count_limited(&[None, None, large, large, None]));
    // Only the last five count.
    assert!(!count_limited(&[
        large, large, large, small, small, small, None, None
    ]));
}

fn count_limit_events() -> (PlanetMap, Vec<ServerEvent>) {
    let truth = world_of(vec![
        planet(500.0, 500.0, 30.0),
        planet(1200.0, 700.0, 30.0),
        planet(900.0, 200.0, 25.0),
    ]);
    let events = [0.0, 10.0, -10.0, 20.0, -20.0]
        .iter()
        .flat_map(|turn| {
            [
                ((350.0, 500.0), 0.0),
                ((1050.0, 700.0), 0.0),
                ((900.0, 400.0), 90.0),
            ]
            .map(|(start, angle)| (start, angle + turn))
        })
        .map(|(start, angle)| shot_in(&truth, start, angle, 6.0))
        .collect();
    (truth, events)
}

// A known count below the truth is flagged once the map at the cap keeps a planet-sized residual;
// the correct count is not, and the cap is never raised.
#[test]
fn a_count_below_the_truth_is_flagged_and_the_correct_count_is_not() {
    let (_, events) = count_limit_events();
    let run = |planets: usize| {
        let (mut estimator, cancelled) = estimator();
        estimator.settings.planets = Some(planets);
        let belief = events
            .iter()
            .filter_map(|event| estimator.observe_settled(event, &cancelled))
            .last()
            .unwrap();
        (belief, estimator.summary())
    };
    let (low, summary) = run(2);
    let limit = low.count_limit.as_ref().unwrap();
    assert_eq!(low.map.planets.len(), 2, "the cap is never raised");
    assert!(limit.at_cap && limit.limited(), "{limit:?}");
    assert_eq!(summary.count_limit, *limit);
    let json = low.diagnostic_json();
    assert_eq!(json["count_limit"]["cap"], 2);
    assert!(json["count_limit"]["detected_at_path"].is_u64());

    let (right, _) = run(3);
    let limit = right.count_limit.as_ref().unwrap();
    assert!(limit.at_cap && !limit.limited(), "{limit:?}");
    // A belief not from the estimator is not assessed (null), never "not limited".
    let other = MapBelief::new(PlanetMap { planets: vec![] }, None);
    assert!(other.diagnostic_json()["count_limit"].is_null());
}

#[test]
fn quiet_recovery_is_bounded_and_yields_to_aims_and_arrivals() {
    let truth = world_of(vec![planet(500.0, 500.0, 30.0)]);
    let event = shot_in(&truth, (350.0, 500.0), 0.0, 4.0);
    let (mut est, cancelled) = estimator();
    est.settings.slice_ceiling = Some(Duration::ZERO);
    est.settings.recovery_slices = 2;
    est.observe(&event, &cancelled);
    assert!(!est.recovery_pending());
    est.settle(&cancelled);
    assert!(!est.search_pending());
    assert!(est.recovery_pending());
    est.step_with_pressure(&cancelled, &cancelled, true);
    est.step_until(&cancelled, &AtomicBool::new(true));
    est.step(&cancelled);
    assert!(est.recovery_pending());
    est.step(&cancelled);
    assert!(!est.recovery_pending());
}

#[test]
fn recovery_can_explain_a_contact_after_normal_work_expires() {
    let truth = world_of(vec![planet(500.0, 500.0, 30.0)]);
    let event = shot_in(&truth, (350.0, 500.0), 0.0, 4.0);
    let (mut est, cancelled) = estimator();
    est.settings.slice_ceiling = Some(Duration::ZERO);
    est.observe_settled(&event, &cancelled);
    assert!(est.recovery_pending());
    est.settings.slice_ceiling = None;
    while est.search_pending() || est.recovery_pending() {
        est.step(&cancelled);
    }
    let belief = est.belief().unwrap();
    assert_eq!(belief.unmatched_contacts, 0);
    assert_eq!(belief.map.planets.len(), 1);
}

#[test]
fn removal_requires_a_deep_interior_sample_and_better_evidence() {
    let (mut est, cancelled) = estimator();
    est.observe_settled(&contact_event(), &cancelled);
    let point = &est.shots[0].obs.points[5];
    let x = f64::from(point.x);
    let y = f64::from(point.y);
    let mut theta = vec![[500.0, 500.0, 30.0], [x, y + 10., 20.]];
    assert_eq!(est.contradicted_planet(&theta), None);
    theta[1][1] = y + 2.;
    assert_eq!(est.contradicted_planet(&theta), Some(1));
    est.search.adopt(theta.clone());
    est.slices_left = 0;
    est.publish(&theta, None, false);
    est.settings.targeted_removal = false;
    assert!(!est.recovery_pending());
    est.settings.targeted_removal = true;
    let evaluations = est.settings.slice_evaluations;
    est.settings.slice_evaluations = 16;
    assert!(!est.recovery_pending());
    est.settings.slice_evaluations = evaluations;
    assert!(est.recovery_pending());
    est.step_with_pressure(&cancelled, &cancelled, true);
    assert_eq!(est.belief().unwrap().map.planets.len(), 2);
    let recovered = est.step(&cancelled).unwrap();
    assert_eq!(recovered.map.planets.len(), 1);
    assert_eq!(est.maintained_planets(), recovered.map.planets);
    assert_eq!(recovered.unmatched_contacts, 0);
    assert!(est.search_pending());
    est.settle(&cancelled);
    assert!(!est.recovery_pending());
}

#[test]
fn neither_launch_dots_nor_terminal_dots_contradict_a_planet() {
    let (mut est, cancelled) = estimator();
    let mut event = contact_event();
    if let ServerEvent::ShotFin { points, .. } = &mut event {
        *points = vec![
            points[0].clone(),
            points[0].clone(),
            points.last().unwrap().clone(),
        ];
    }
    est.observe(&event, &cancelled);
    let points = &est.shots[0].obs.points;
    for p in points {
        assert_eq!(
            est.contradicted_planet(&[[p.x.into(), p.y.into(), 20.]]),
            None
        );
    }
}

#[test]
fn keep_a_contradicted_planet_when_a_refit_explains_the_paths() {
    let truth = world_of(vec![planet(500., 500., 30.), planet(1100., 500., 25.)]);
    let (mut est, cancelled) = estimator();
    let events = [
        shot_in(&truth, (350., 500.), 0., 4.),
        shot_in(&truth, (950., 500.), 0., 4.),
        shot_in(&truth, (1250., 500.), 180., 4.),
        shot_in(&truth, (1100., 350.), 270., 4.),
    ];
    est.observe_batch(&events, &cancelled);
    let theta = vec![[500., 500., 30.], [1070., 500., 20.]];
    assert_eq!(est.contradicted_planet(&theta), Some(1));
    est.settings.targeted_removal = true;
    est.search.adopt(theta.clone());
    est.slices_left = 0;
    est.polish_due = false;
    est.publish(&theta, None, false);
    assert!(est.recovery_pending());
    assert!(est.step(&cancelled).is_none());
    assert_eq!(est.search.theta, theta);
    assert!(!est.removal_due());
}

#[test]
fn spawn_evidence_requires_a_distinct_path_in_the_same_epoch() {
    let mut est = Estimator::default();
    let stop = AtomicBool::new(false);
    est.observe_batch(
        &[
            position(1, 100., 200.),
            position(2, 100., 200.),
            good_shot(),
            position(1, 500., 600.),
            good_shot(),
        ],
        &stop,
    );
    assert_eq!(est.spawns, [[100., 200.]]);
    est.reset();
    assert!(est.spawns.is_empty());
    est.observe_batch(&[position(2, 500., 600.), good_shot()], &stop);
    assert_eq!(est.spawns, [[500., 600.]]);
}

#[test]
fn spawn_contradiction_can_nominate_a_disk_without_crossing_it() {
    let mut est = Estimator::default();
    est.spawns = vec![[100., 100.], [1100., 100.]];
    let mut theta = [[125., 100., 20.], [190., 100., 30.]];
    est.settings.spawn_removal = SpawnRemoval::Clearance;
    assert_eq!(est.contradicted_planet(&theta), None);
    est.settings.spawn_removal = SpawnRemoval::ClearanceAndPotential;
    // Both minimum-size disks could explain the excess, so neither is singled out.
    assert_eq!(
        est.contradicted_planet(&[[125., 100., 20.], [75., 100., 20.]]),
        None
    );
    assert_eq!(est.contradicted_planet(&theta), Some(0));
    theta[0][0] = 500.;
    assert_eq!(est.contradicted_planet(&theta), None);
    theta[0][0] = 123.;
    est.spawns.truncate(1);
    est.settings.spawn_removal = SpawnRemoval::Off;
    assert_eq!(est.contradicted_planet(&theta), None);
    est.settings.spawn_removal = SpawnRemoval::Clearance;
    assert_eq!(est.contradicted_planet(&theta), Some(0));
    theta[0][2] = 25.;
    assert_eq!(est.contradicted_planet(&theta), None);
}

#[test]
fn early_removal_borrows_one_recovery_slice_and_preserves_ordinary_work() {
    let (mut est, stop) = estimator();
    est.observe_settled(&contact_event(), &stop);
    let point = &est.shots[0].obs.points[5];
    let theta = vec![[500., 500., 30.], [point.x.into(), point.y.into(), 20.]];
    est.search.adopt(theta.clone());
    est.publish(&theta, None, false);
    est.slices_left = est.settings.slices_per_path;
    est.settings.removal_after_slices = Some(0);
    est.settings.recovery_slices = 1;
    est.step_until(&stop, &AtomicBool::new(true));
    assert_eq!(est.slice_stops().removal_trials, 0);
    let recovered = est.step(&stop).unwrap();
    assert_eq!(recovered.map.planets.len(), 1);
    assert_eq!(est.slice_stops().removal_accepted, 1);
    assert_eq!(est.slices_left, est.settings.slices_per_path);
    assert_eq!(est.recovery_used, 1);
    assert!(est.search_pending());
}

/// A refresh makes the published full-row refit the maintained map, and measuring the noise
/// against it lowers the model error that older maps left in the window.
#[test]
fn a_refresh_takes_the_refit_back_into_the_maintained_map() {
    let (_, shots) = synthetic_world(7001, 4, 16);
    let run = |refresh_every| {
        let mut est = Estimator::new(Settings {
            slice_ceiling: None,
            threads: 1,
            refresh_every,
            ..Settings::default()
        });
        for shot in &shots {
            let event = ServerEvent::ShotFin {
                player_id: shot.player_id,
                angle: shot.angle_degrees,
                velocity: shot.velocity,
                points: shot.points.clone(),
            };
            est.observe(&event, &AtomicBool::new(false));
            est.settle(&AtomicBool::new(false));
        }
        est
    };
    let (kept, refreshed) = (run(None), run(Some(16)));
    assert_eq!(refreshed.refreshed_at, 16);
    assert_eq!(refreshed.series.len(), noise::WINDOW);
    assert!(refreshed.model.scale < kept.model.scale);
    let published = |est: &Estimator| est.belief().unwrap().map.planets.clone();
    assert_eq!(refreshed.maintained_planets(), published(&refreshed));
    assert_ne!(kept.maintained_planets(), published(&kept));
}

/// A settled map only records the paths it explains. A path it does not explain brings a refit, and
/// when that does not explain it either, ordinary work resumes.
#[test]
fn a_settled_map_is_only_reopened_by_a_path_it_cannot_explain() {
    let (planets, shots) = synthetic_world(7001, 4, 40);
    let truth = PlanetMap { planets };
    let hour = Some(Duration::from_secs(3600));
    let mut est = Estimator::new(Settings {
        slice_ceiling: hour,
        settled_refit: hour,
        threads: 1,
        ..Settings::default()
    });
    let stop = AtomicBool::new(false);
    let observe = |est: &mut Estimator, event: &ServerEvent| {
        est.observe(event, &stop);
    };
    let settle = |est: &mut Estimator| {
        est.settle(&AtomicBool::new(false));
    };
    for shot in &shots {
        let event = ServerEvent::ShotFin {
            player_id: shot.player_id,
            angle: shot.angle_degrees,
            velocity: shot.velocity,
            points: shot.points.clone(),
        };
        observe(&mut est, &event);
        settle(&mut est);
    }
    let map = est.maintained_planets();
    assert_eq!(map.len(), truth.planets.len());
    let recorded = est.slice_stops().settled_paths;
    let start = (900.0, 500.0);
    observe(&mut est, &shot_in(&truth, start, 77.0, 9.0));
    assert_eq!(est.slice_stops().settled_paths, recorded + 1);
    assert_eq!(est.slice_stops().doubted_paths, 0);
    assert!(!est.search_pending());
    assert_eq!(est.maintained_planets(), map);

    let mut more = truth.clone();
    more.planets.push(planet_at([960.0, 380.0, 25.0]));
    observe(&mut est, &shot_in(&more, start, 77.0, 9.0));
    assert_eq!(est.slice_stops().doubted_paths, 1);
    assert_eq!(est.maintained_planets(), map);
    assert!(est.search_pending());
    settle(&mut est);
    assert_eq!(est.slice_stops().unsettled, 1);
    let recorded = est.slice_stops().settled_paths;
    observe(&mut est, &shot_in(&truth, start, 80.0, 9.0));
    assert_eq!(est.slice_stops().settled_paths, recorded);
}
