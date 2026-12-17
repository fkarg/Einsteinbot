//! Evaluation and diagnosis. Truth scores estimator and policy outputs. In explicit
//! oracle targeting experiments, the policy also aims on the true map.
mod aim_data;
mod aim_fractional;
mod aim_pilot;
mod aim_pool;
mod aim_rank;
mod config;
mod counterfactual;
mod degrade;
mod eval;
mod evidence;
mod firing;
mod flex;
mod games;
mod hit_probability;
mod prepared;
mod report;
mod schedule;
mod sparse;
mod targeting;
mod wave;
mod world;

const USAGE: &str = "Usage: devtool <subcommand> [options] (--help after a subcommand for its options)
  aim-data        export exact integer shot labels for one synthetic oracle map (JSON)
  aim-fractional-data  compare matched integer and half-step velocity probes (JSON)
  aim-pilot       compare default and wider targeting search on one synthetic oracle map (JSON)
  aim-rank-data   export recorded shot menus with frozen-roster oracle labels (JSON)
  aim-pool-data   re-run the search on recorded decisions and export every ranked hit (JSON)
  play-short-angles  run the live client with verified shorter hit angles for a paired game
  play-full-angles  run the live client with the byte-budget angle fallback disabled
  play-sparse ordinary|refined|always|60|96|96-screen|adaptive|recover  run a single live client with asynchronous opening fits
  play-best        forecast BEST at impact on learned 60 Hz harness rounds
  play-wide        retry long predicted hits with a finer angular search
  play-fog-wait    wait on predicted hits with high cumulative fog exposure
  play-reaim bearing|bracket  try short direct hits on roster-triggered aims
  play-wave        start a progressive 144-tick wave on respawn in a paired game
                   [--direct-grid | --fmm-library PATH] uses a grid after the first checkpoint
  eval            one config on one world at one fidelity: estimator and targeting metrics (JSON), cached
  degrade         D1-D6 degradation ladders: the truth map degraded, chosen shots flown on the truth
  prepared-verify replay prepared-route verification on recorded decisions: stage cost, choice (JSON lines)
  wave-replay     compare direct, cold and spawn-warmed first waves (JSON lines)
  flex-replay     compare flex rules on recorded decisions (JSON)
  firing-replay   replay the firing step clock and energy ledger on recorded captures (JSON lines)
  games           independent games of a capture database (duplicate maps across captures merged)
  capture-report  recorded paths of a capture: repeats, coverage overlap, oracle path RMSE
  sparse DB       score native opening fits on capture 2 with explicit referee evaluation
  schedule        the estimator under live timing: one path every MS of wall clock, publish lag";

fn main() {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("sparse") => sparse::run(args),
        Some("aim-data") => aim_data::run(args),
        Some("aim-fractional-data") => aim_fractional::run(args),
        Some("aim-pilot") => aim_pilot::run(args),
        Some("aim-rank-data") => aim_rank::run(args),
        Some("aim-pool-data") => aim_pool::run(args),
        Some("play-short-angles") => play_angle_experiment(args, true),
        Some("play-full-angles") => play_angle_experiment(args, false),
        Some("play-reaim") => play_reaim(args),
        Some("play-sparse") => play_sparse(args),
        Some("play-best") => play_targeting(args, |settings| settings.experiment_best = true),
        Some("play-wide") => play_targeting(args, |settings| settings.experiment_widen = true),
        Some("play-fog-wait") => {
            play_targeting(args, |settings| settings.experiment_fog_wait = true)
        }
        Some("eval") => eval::parse(args).and_then(|a| a.map_or(Ok(()), eval::run)),
        Some("degrade") => degrade::run(args),
        Some("flex-replay") => flex::run(args),
        Some("firing-replay") => firing::run(args),
        Some("games") => games::run(args),
        Some("play-wave") => wave::play(args),
        Some("wave-replay") => wave::run(args),
        Some("prepared-verify") => prepared::run(args),
        Some("capture-report") => report::run(args).map_err(|e| e.to_string()),
        Some("schedule") => schedule::run(args),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.to_owned()),
    };
    if let Err(error) = result {
        eprintln!("devtool: {error}");
        std::process::exit(2);
    }
}

fn play_targeting(
    args: impl Iterator<Item = String>,
    configure: impl FnOnce(&mut einsteinbot::strategy::TargetingSettings),
) -> Result<(), String> {
    let Some(mut config) = einsteinbot::config::load_args(args)? else {
        return Ok(());
    };
    configure(&mut config.targeting_settings);
    einsteinbot::client::run(&config).map_err(|error| error.to_string())
}

fn play_reaim(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    use einsteinbot::strategy::ReaimSearch;
    let arm = match args.next().as_deref() {
        Some("bearing") => ReaimSearch::Bearing,
        Some("bracket") => ReaimSearch::Bracket,
        _ => return Err("Usage: devtool play-reaim bearing|bracket [client options]".into()),
    };
    let Some(mut config) = einsteinbot::config::load_args(args)? else {
        return Ok(());
    };
    if !config.targeting || config.dummy || config.precompute_targets.is_some() {
        return Err("re-aim experiments require default wave targeting".into());
    }
    config.targeting_settings.reaim_search = arm;
    einsteinbot::client::run(&config).map_err(|error| error.to_string())
}

fn play_angle_experiment(
    args: impl Iterator<Item = String>,
    always_shorten: bool,
) -> Result<(), String> {
    let Some(mut config) = einsteinbot::config::load_args(args)? else {
        return Ok(());
    };
    if config.precompute_targets == Some(true) {
        return Err("angle experiments require ordinary targeting; disable --precompute-targets in both arms".into());
    }
    if !config.targeting || config.dummy {
        return Err("angle experiments require targeting enabled".into());
    }
    config.targeting_settings.experiment_short_angles = always_shorten;
    config.targeting_settings.disable_budget_angles = true;
    einsteinbot::client::run_with_route_preparation(&config, None)
        .map_err(|error| error.to_string())
}

fn play_sparse(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    use einsteinbot::strategy::SparsePolicy::{AlwaysRefined, Ordinary, Refined, Until};
    let (policy, gate, screen) = match args.next().as_deref() {
        Some("ordinary") => (Some(Ordinary), None, false),
        Some("always") => (Some(AlwaysRefined), None, false),
        Some("refined") => (Some(Refined), None, false),
        Some("60") => (Some(Until(60)), None, false),
        Some("96") => (Some(Until(96)), None, false),
        Some("96-screen") => (Some(Until(96)), None, true),
        Some("adaptive") => (Some(Until(192)), Some(60), false),
        Some("recover") => (Some(Until(192)), Some(96), false),
        _ => return Err(
            "Usage: devtool play-sparse ordinary|refined|always|60|96|96-screen|adaptive|recover [client options]"
                .into(),
        ),
    };
    let Some(mut config) = einsteinbot::config::load_args(args)? else {
        return Ok(());
    };
    if !config.supports_sparse_opening() {
        return Err(
            "sparse trial requires one non-oracle targeting client with the default planet prior"
                .into(),
        );
    }
    config.targeting_settings.sparse_policy = policy;
    config.targeting_settings.sparse_gate_from = gate;
    config.targeting_settings.sparse_timings = true;
    config.targeting_settings.sparse_screen = screen;
    einsteinbot::client::run(&config).map_err(|error| error.to_string())
}
