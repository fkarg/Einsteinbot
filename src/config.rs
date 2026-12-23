use rand::seq::IndexedRandom;
use serde::Deserialize;
use std::path::PathBuf;

use crate::strategy::TargetingSettings;

const SCIENTIST_NAMES: &[&str] = &[
    "Einstein", "Curie", "Galilei", "Feynman", "Noether", "Faraday", "Maxwell", "Hawking",
    "Turing", "Herschel", "Hubble",
];

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub record: bool,
    pub dummy: bool,
    pub targeting: bool,
    pub oracle_map_for_policy: bool,
    /// An explicit opt-in to legacy Newton preparation or an opt-out of target precompute.
    pub precompute_targets: Option<bool>,
    pub clients: usize,
    /// Dummy sessions to run beside `clients` (`--dummies`), whatever mode those are in.
    pub dummies: usize,
    pub db_path: PathBuf,
    /// The known total planet count of the server's maps (its `planets` setting, 1-64), used as
    /// fixed by the estimator; `None`: estimated with a broad prior.
    pub planets: Option<usize>,
    /// Learn the planet count over the session (P25, `--learn-planets`): start at 24 (or at
    /// `planets` when given, P26), one up on the count-limit warning, one down on the too-high
    /// signal.
    pub learn_planets: bool,
    /// With `learn_planets`, carry the learned count and its prior to the next map (P26;
    /// `--no-carry-planets` for servers whose count varies between maps).
    pub carry_planets: bool,
    /// Show the live terminal view when stdout is a terminal (`--no-tui`: plain logging).
    pub tui: bool,
    /// Targeting constants (`--targeting-settings`, a JSON file of `TargetingSettings`; missing
    /// keys take the defaults). `angle_step_degrees` is ignored: each session's angle step
    /// comes from its index (8, 10, 12 degrees). For ablation runs (tournament variants).
    pub targeting_settings: TargetingSettings,
}

impl AppConfig {
    /// The sparse fitter has no shared publication or configurable planet prior.
    pub fn supports_sparse_opening(&self) -> bool {
        (self.clients == 1 || self.targeting_settings.experiment_sparse_clients)
            && self.targeting
            && !self.dummy
            && !self.oracle_map_for_policy
            && self.planets.is_none()
            && !self.learn_planets
    }
}

#[derive(Debug, Default)]
struct CliOptions {
    config_path: Option<PathBuf>,
    host: Option<String>,
    port: Option<String>,
    name: Option<String>,
    record: Option<bool>,
    dummy: Option<bool>,
    targeting: Option<bool>,
    oracle_map_for_policy: Option<bool>,
    precompute_targets: Option<bool>,
    clients: Option<String>,
    dummies: Option<String>,
    db_path: Option<PathBuf>,
    planets: Option<String>,
    learn_planets: Option<bool>,
    carry_planets: Option<bool>,
    tui: Option<bool>,
    targeting_settings: Option<PathBuf>,
    flex: crate::flex::FlexRules,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileOptions {
    host: Option<String>,
    port: Option<u16>,
    name: Option<String>,
    record: Option<bool>,
    dummy: Option<bool>,
    targeting: Option<bool>,
    oracle_map_for_policy: Option<bool>,
    precompute_targets: Option<bool>,
    clients: Option<usize>,
    dummies: Option<usize>,
    db_path: Option<PathBuf>,
    planets: Option<usize>,
    learn_planets: Option<bool>,
    carry_planets: Option<bool>,
    tui: Option<bool>,
    targeting_settings: Option<PathBuf>,
}

#[derive(Debug, Default)]
struct EnvOptions {
    host: Option<String>,
    port: Option<String>,
    name: Option<String>,
    record: Option<String>,
    dummy: Option<String>,
    targeting: Option<String>,
    oracle_map_for_policy: Option<String>,
    precompute_targets: Option<String>,
    clients: Option<String>,
    dummies: Option<String>,
    db_path: Option<PathBuf>,
    planets: Option<String>,
    learn_planets: Option<String>,
    carry_planets: Option<String>,
    tui: Option<String>,
    targeting_settings: Option<PathBuf>,
}

enum ParsedCli {
    Help,
    Options(CliOptions),
}

pub fn load() -> Result<Option<AppConfig>, String> {
    load_args(std::env::args().skip(1))
}

pub fn load_args(args: impl Iterator<Item = String>) -> Result<Option<AppConfig>, String> {
    let cli = match parse_args(args)? {
        ParsedCli::Help => {
            print_help();
            return Ok(None);
        }
        ParsedCli::Options(cli) => cli,
    };
    let env = EnvOptions::from_process()?;
    let config_path = cli
        .config_path
        .clone()
        .or_else(|| std::env::var_os("EINSTEINBOT_CONFIG").map(PathBuf::from));
    let file = match config_path {
        Some(path) => {
            let contents = std::fs::read_to_string(&path)
                .map_err(|error| format!("cannot read config {}: {error}", path.display()))?;
            toml::from_str(&contents)
                .map_err(|error| format!("cannot parse config {}: {error}", path.display()))?
        }
        None => FileOptions::default(),
    };

    resolve(cli, env, file).map(Some)
}

impl EnvOptions {
    fn from_process() -> Result<Self, String> {
        let get = |key: &str| std::env::var(key).ok();
        Ok(Self {
            host: get("EINSTEINBOT_HOST"),
            port: get("EINSTEINBOT_PORT"),
            name: get("EINSTEINBOT_NAME"),
            record: get("EINSTEINBOT_RECORD"),
            dummy: get("EINSTEINBOT_DUMMY"),
            targeting: get("EINSTEINBOT_TARGETING"),
            oracle_map_for_policy: get("EINSTEINBOT_ORACLE_MAP"),
            precompute_targets: get("EINSTEINBOT_PRECOMPUTE_TARGETS"),
            clients: get("EINSTEINBOT_CLIENTS"),
            dummies: get("EINSTEINBOT_DUMMIES"),
            db_path: get("EINSTEINBOT_DB_PATH").map(PathBuf::from),
            planets: get("EINSTEINBOT_PLANETS"),
            learn_planets: get("EINSTEINBOT_LEARN_PLANETS"),
            carry_planets: get("EINSTEINBOT_CARRY_PLANETS"),
            tui: get("EINSTEINBOT_TUI"),
            targeting_settings: get("EINSTEINBOT_TARGETING_SETTINGS").map(PathBuf::from),
        })
    }
}

fn resolve(cli: CliOptions, env: EnvOptions, file: FileOptions) -> Result<AppConfig, String> {
    let host = cli
        .host
        .or(env.host)
        .or(file.host)
        .unwrap_or_else(|| "127.0.0.1".to_owned());
    if host.trim().is_empty() {
        return Err("host cannot be empty".to_owned());
    }

    let port = if let Some(value) = cli.port {
        parse_port(&value, "--port")?
    } else if let Some(value) = env.port {
        parse_port(&value, "EINSTEINBOT_PORT")?
    } else {
        file.port.unwrap_or(3490)
    };
    if port == 0 {
        return Err("port must be greater than zero".to_owned());
    }

    let name = cli
        .name
        .or(env.name)
        .or(file.name)
        .unwrap_or_else(random_scientist_name);
    if name.trim().is_empty() {
        return Err("name cannot be empty".to_owned());
    }
    if name.len() > 15 {
        return Err("name cannot exceed NewtonWars' 15-byte limit".to_owned());
    }
    if !name.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        return Err("name must contain printable ASCII only".to_owned());
    }
    let clients = if let Some(value) = cli.clients {
        parse_count(&value, "--clients")?
    } else if let Some(value) = env.clients {
        parse_count(&value, "EINSTEINBOT_CLIENTS")?
    } else {
        file.clients.unwrap_or(1)
    };
    if clients == 0 || clients > 16 {
        return Err("clients must be between 1 and 16".to_owned());
    }
    let dummies = if let Some(value) = cli.dummies {
        parse_count(&value, "--dummies")?
    } else if let Some(value) = env.dummies {
        parse_count(&value, "EINSTEINBOT_DUMMIES")?
    } else {
        file.dummies.unwrap_or(0)
    };
    if dummies > 16 - clients {
        return Err("clients and dummies together cannot exceed 16".to_owned());
    }
    let planets = if let Some(value) = cli.planets {
        Some(parse_count(&value, "--planets")?)
    } else if let Some(value) = env.planets {
        Some(parse_count(&value, "EINSTEINBOT_PLANETS")?)
    } else {
        file.planets
    };
    if planets.is_some_and(|n| !(1..=64).contains(&n)) {
        return Err("planets must be between 1 and 64 (the server's range)".to_owned());
    }

    let mut targeting_settings = match cli
        .targeting_settings
        .or(env.targeting_settings)
        .or(file.targeting_settings)
    {
        Some(path) => {
            let text = std::fs::read_to_string(&path).map_err(|error| {
                format!("cannot read targeting settings {}: {error}", path.display())
            })?;
            serde_json::from_str(&text).map_err(|error| {
                format!(
                    "cannot parse targeting settings {}: {error}",
                    path.display()
                )
            })?
        }
        None => TargetingSettings::default(),
    };

    targeting_settings.flex = cli.flex;

    Ok(AppConfig {
        host,
        port,
        name,
        record: if let Some(record) = cli.record {
            record
        } else if let Some(value) = env.record {
            parse_bool(&value, "EINSTEINBOT_RECORD")?
        } else {
            file.record.unwrap_or(true)
        },
        dummy: if let Some(dummy) = cli.dummy {
            dummy
        } else if let Some(value) = env.dummy {
            parse_bool(&value, "EINSTEINBOT_DUMMY")?
        } else {
            file.dummy.unwrap_or(false)
        },
        targeting: if let Some(targeting) = cli.targeting {
            targeting
        } else if let Some(value) = env.targeting {
            parse_bool(&value, "EINSTEINBOT_TARGETING")?
        } else {
            file.targeting.unwrap_or(true)
        },
        oracle_map_for_policy: if let Some(oracle_map) = cli.oracle_map_for_policy {
            oracle_map
        } else if let Some(value) = env.oracle_map_for_policy {
            parse_bool(&value, "EINSTEINBOT_ORACLE_MAP")?
        } else {
            file.oracle_map_for_policy.unwrap_or(false)
        },
        precompute_targets: if let Some(value) = cli.precompute_targets {
            Some(value)
        } else if let Some(value) = env.precompute_targets {
            Some(parse_bool(&value, "EINSTEINBOT_PRECOMPUTE_TARGETS")?)
        } else {
            file.precompute_targets
        },
        clients,
        dummies,
        db_path: cli
            .db_path
            .or(env.db_path)
            .or(file.db_path)
            .unwrap_or_else(|| PathBuf::from("einsteinbot.sqlite3")),
        planets,
        learn_planets: if let Some(learn) = cli.learn_planets {
            learn
        } else if let Some(value) = env.learn_planets {
            parse_bool(&value, "EINSTEINBOT_LEARN_PLANETS")?
        } else {
            file.learn_planets.unwrap_or(false)
        },
        carry_planets: if let Some(carry) = cli.carry_planets {
            carry
        } else if let Some(value) = env.carry_planets {
            parse_bool(&value, "EINSTEINBOT_CARRY_PLANETS")?
        } else {
            file.carry_planets.unwrap_or(true)
        },
        tui: if let Some(tui) = cli.tui {
            tui
        } else if let Some(value) = env.tui {
            parse_bool(&value, "EINSTEINBOT_TUI")?
        } else {
            file.tui.unwrap_or(true)
        },
        targeting_settings,
    })
}

fn random_scientist_name() -> String {
    SCIENTIST_NAMES
        .choose(&mut rand::rng())
        .expect("scientist name list is not empty")
        .to_string()
}

fn parse_args<I>(args: I) -> Result<ParsedCli, String>
where
    I: IntoIterator<Item = String>,
{
    let mut args = args.into_iter();
    let mut options = CliOptions::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(ParsedCli::Help),
            "--config" => options.config_path = Some(PathBuf::from(value(&mut args, &arg)?)),
            "--host" => options.host = Some(value(&mut args, &arg)?),
            "--port" => options.port = Some(value(&mut args, &arg)?),
            "--name" => options.name = Some(value(&mut args, &arg)?),
            "--db-path" => options.db_path = Some(PathBuf::from(value(&mut args, &arg)?)),
            "--no-record" => options.record = Some(false),
            "--dummy" => options.dummy = Some(true),
            "--no-dummy" => options.dummy = Some(false),
            "--target" => options.targeting = Some(true),
            "--no-target" => options.targeting = Some(false),
            "--oracle-map" => options.oracle_map_for_policy = Some(true),
            "--no-oracle-map" => options.oracle_map_for_policy = Some(false),
            "--precompute-targets" => options.precompute_targets = Some(true),
            "--no-precompute-targets" => options.precompute_targets = Some(false),
            "--flex" => options.flex = crate::flex::FlexRules::ALL,
            "--flex-orbit" => options.flex.orbit = true,
            "--flex-half-orbit" => options.flex.half_orbit = true,
            "--flex-single-projectile" => options.flex.single_projectile = true,
            "--flex-blocked-loop" => options.flex.blocked_loop = true,
            "--flex-s-curve" => options.flex.s_curve = true,
            "--flex-fixed-speed" => options.flex.fixed_speed = true,
            "--flex-overtake" => options.flex.overtake = true,
            "--flex-long-goodbye" => options.flex.long_goodbye = true,
            "--clients" => options.clients = Some(value(&mut args, &arg)?),
            "--dummies" | "--dummys" => options.dummies = Some(value(&mut args, &arg)?),
            "--planets" => options.planets = Some(value(&mut args, &arg)?),
            "--learn-planets" => options.learn_planets = Some(true),
            "--no-carry-planets" => options.carry_planets = Some(false),
            "--tui" => options.tui = Some(true),
            "--no-tui" => options.tui = Some(false),
            "--targeting-settings" => {
                options.targeting_settings = Some(PathBuf::from(value(&mut args, &arg)?))
            }
            _ => return Err(format!("unknown argument: {arg}\n\n{}", help_text())),
        }
    }
    Ok(ParsedCli::Options(options))
}

fn parse_count(value: &str, source: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|error| format!("invalid {source} value {value:?}: {error}"))
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn value<I>(args: &mut I, option: &str) -> Result<String, String>
where
    I: Iterator<Item = String>,
{
    args.next()
        .ok_or_else(|| format!("missing value for {option}"))
}

fn parse_bool(value: &str, source: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(format!(
            "invalid {source} value {value:?}; use true or false"
        )),
    }
}

fn parse_port(value: &str, source: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .map_err(|error| format!("invalid {source} value {value:?}: {error}"))
}

fn print_help() {
    print!("{}", help_text());
}

fn help_text() -> &'static str {
    concat!(
        "Usage: einsteinbot [OPTIONS]\n\
     \n\
     Options:\n\
       --config PATH      Read TOML configuration\n\
       --host HOST        NewtonWars host (default: 127.0.0.1)\n\
       --port PORT        NewtonWars port (default: 3490)\n\
       --name NAME        Bot name (default: random scientist name)\n\
       --no-record         Disable SQLite recording\n\
       --dummy             Fire low-energy random shots\n\
       --no-dummy          Disable dummy actions\n\
       --target            Target players using trajectory search (default)\n\
       --no-target         Disable targeting (observe only)\n\
       --oracle-map        Allow local Planets events to drive targeting\n\
       --no-oracle-map     Ignore Planets events for targeting (default)\n\
       --precompute-targets  Use legacy Newton preparation instead of the default wave\n\
       --no-precompute-targets  Use only ordinary trajectory search\n\
       --clients N         Request N bot connections (default: 1, max: 16)\n\
       --dummies N         Add N dummy connections beside the clients (default: 0)\n\
       --db-path PATH      SQLite file (default: einsteinbot.sqlite3)\n\
       --planets N         Known planet count of the server's maps (fixed; default: estimated)\n\
       --learn-planets     Learn the planet count over the session from 24 (or from --planets N)\n\
       --no-carry-planets  With --learn-planets, start every map afresh (servers whose count varies)\n\
       --no-tui            Plain logging instead of the live terminal view\n\
       --targeting-settings PATH  JSON file of targeting constants (ablation runs)\n\
       -h, --help          Show this help\n\
     \n\
     Precedence: command line, environment, TOML config, defaults.\n\
     Environment: EINSTEINBOT_CONFIG, _HOST, _PORT, _NAME, _RECORD, _DUMMY, _TARGETING, _ORACLE_MAP, _PRECOMPUTE_TARGETS, _CLIENTS, _DUMMIES, _DB_PATH, _PLANETS, _LEARN_PLANETS, _CARRY_PLANETS, _TUI, _TARGETING_SETTINGS.\n",
        r#"
Flex rules (off by default)
  --flex                   Enable every flex rule listed below.
  --flex-orbit             Require a predicted hit after a 360° turn around one planet.
  --flex-half-orbit        Require a predicted hit after a 180° turn around one planet.
  --flex-single-projectile Wait until the previous deliberate shot ends. Debris is exempt.
                           With Overtake, allow its qualifying second shot only.
  --flex-blocked-loop      Require a full loop and a planet blocking the direct line to the target.
  --flex-s-curve           Require opposite 90° sweeps around two planets and at least 30° of
                           heading change in each direction.
  --flex-fixed-speed       Use launch speed 10 for the whole match.
  --flex-overtake          Start with a shot expected to fly at least one second. Then aim
                           to hit a different opponent before that shot lands. The pair
                           may have at most two deliberate shots in flight.
  --flex-long-goodbye      Require a full-loop hit predicted to land after an incoming shot
                           kills us, with our shot already in flight.

  Shape rules allow ordinary aim until 96 fitted paths on each map. An explicit
  oracle map is ready immediately. Individual flags combine as requirements.
  Flex rules apply to targeting. Shape, timing and fixed-speed rules use full search.

  Estimated gameplay penalties (120 mature decisions across five recorded maps)
    Full orbit         91% fewer verified hits (8 vs 87 unrestricted)
    Half orbit          6% fewer (82 vs 87)
    Single projectile  38% fewer (54 vs 87), or 53% fewer kills when dropping
                       overlapping launches from a separate match's fixed schedule
    Blocked loop       98% fewer (2 vs 87)
    S-curve            38% fewer (54 vs 87)
    Fixed speed        46% fewer (47 vs 87)
    Overtake           Candidate pairs in 69 of 120 decisions (58%), before
                       checking both hits or replaying the second launch
    Long Goodbye       2 verified hits vs 87 unrestricted, using recorded
                       respawn times as a proxy for predicted incoming hits

  Estimates use recorded rosters. Live kills per minute can differ.
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_precomputation_at_default_differs_from_disabling_it() {
        let config = |value| {
            resolve(
                CliOptions {
                    precompute_targets: value,
                    ..CliOptions::default()
                },
                EnvOptions::default(),
                FileOptions::default(),
            )
            .unwrap()
        };
        assert_eq!(config(None).precompute_targets, None);
        assert_eq!(config(Some(false)).precompute_targets, Some(false));
        assert_eq!(config(Some(true)).precompute_targets, Some(true));
    }

    #[test]
    fn command_line_values_override_environment_and_config() {
        let config = resolve(
            CliOptions {
                name: Some("Einstein".to_owned()),
                port: Some("3491".to_owned()),
                ..CliOptions::default()
            },
            EnvOptions {
                name: Some("Curie".to_owned()),
                port: Some("3492".to_owned()),
                ..EnvOptions::default()
            },
            FileOptions {
                name: Some("Turing".to_owned()),
                port: Some(3493),
                ..FileOptions::default()
            },
        )
        .unwrap();

        assert_eq!(config.name, "Einstein");
        assert_eq!(config.port, 3491);
        assert!(config.record);
    }

    #[test]
    fn random_scientist_list_excludes_newton() {
        assert!(
            !SCIENTIST_NAMES
                .iter()
                .any(|name| name.to_ascii_lowercase().contains("newton"))
        );
        assert!(SCIENTIST_NAMES.contains(&random_scientist_name().as_str()));
    }

    #[test]
    fn flex_enables_every_rule_and_individual_flags_still_compose() {
        let flags = [
            "--flex-orbit",
            "--flex-half-orbit",
            "--flex-single-projectile",
            "--flex-blocked-loop",
            "--flex-s-curve",
            "--flex-fixed-speed",
            "--flex-overtake",
            "--flex-long-goodbye",
        ];
        let rules = |args: &[&str]| {
            load_args(args.iter().map(|arg| (*arg).to_owned()))
                .unwrap()
                .unwrap()
                .targeting_settings
                .flex
        };
        let all = rules(&["--flex"]);
        assert!(
            all.orbit
                && all.half_orbit
                && all.single_projectile
                && all.blocked_loop
                && all.s_curve
                && all.fixed_speed
                && all.overtake
                && all.long_goodbye
        );
        assert_eq!(all, rules(&flags));
        let pair = rules(&["--flex-single-projectile", "--flex-overtake"]);
        assert!(pair.single_projectile && pair.overtake && !pair.orbit);
        assert!(!help_text().contains("--flex-double"));
    }

    #[test]
    fn targeting_settings_file_overrides_named_keys_and_rejects_unknown_ones() {
        let dir = std::env::temp_dir().join(format!("einsteinbot-ts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let load = |json: &str| {
            let path = dir.join("settings.json");
            std::fs::write(&path, json).unwrap();
            resolve(
                CliOptions {
                    targeting_settings: Some(path),
                    ..CliOptions::default()
                },
                EnvOptions::default(),
                FileOptions::default(),
            )
        };
        let config = load(r#"{"doom_threshold": 2.0, "residual_correction": false}"#).unwrap();
        assert_eq!(config.targeting_settings.doom_threshold, 2.0);
        assert!(!config.targeting_settings.residual_correction);
        assert!(!config.targeting_settings.disable_budget_angles);
        assert_eq!(config.targeting_settings.bounty_value, 0.6);
        let full = load(r#"{"bounty_value": 1.0}"#).unwrap();
        assert_eq!(full.targeting_settings.bounty_value, 1.0);
        assert!(load(r#"{"doom": 2.0}"#).is_err());
        assert!(load(r#"{"disable_budget_angles": true}"#).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_names_the_server_would_truncate() {
        let result = resolve(
            CliOptions {
                name: Some("sixteen characters".to_owned()),
                ..CliOptions::default()
            },
            EnvOptions::default(),
            FileOptions::default(),
        );

        assert!(result.unwrap_err().contains("15-byte limit"));
    }

    #[test]
    fn parses_env_values_and_cli_overrides_invalid_env_values() {
        let env = EnvOptions {
            port: Some("3499".to_owned()),
            record: Some("yes".to_owned()),
            ..EnvOptions::default()
        };
        let config = resolve(CliOptions::default(), env, FileOptions::default()).unwrap();

        assert_eq!(config.port, 3499);
        assert!(config.record);

        let env = EnvOptions {
            port: Some("not-a-port".to_owned()),
            record: Some("not-a-bool".to_owned()),
            ..EnvOptions::default()
        };
        let config = resolve(
            CliOptions {
                port: Some("3500".to_owned()),
                record: Some(false),
                ..CliOptions::default()
            },
            env,
            FileOptions::default(),
        )
        .unwrap();

        assert_eq!(config.port, 3500);
        assert!(!config.record);
    }

    #[test]
    fn sparse_opening_requires_one_blind_client_with_the_standard_prior() {
        let config = resolve(
            CliOptions::default(),
            EnvOptions::default(),
            FileOptions::default(),
        )
        .unwrap();
        assert!(config.supports_sparse_opening());
        for args in [
            vec!["--clients", "2"],
            vec!["--oracle-map"],
            vec!["--no-target"],
            vec!["--dummy"],
            vec!["--planets", "12"],
            vec!["--learn-planets"],
        ] {
            let ParsedCli::Options(cli) = parse_args(args.into_iter().map(str::to_owned)).unwrap()
            else {
                panic!("expected options")
            };
            let mut config = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();
            assert!(!config.supports_sparse_opening());
            // The experiment lifts only the limit to one client.
            config.targeting_settings.experiment_sparse_clients = true;
            assert_eq!(config.supports_sparse_opening(), config.clients == 2);
        }
    }

    #[test]
    fn no_record_flag_disables_default_recording() {
        let ParsedCli::Options(cli) = parse_args(["--no-record".to_owned()]).unwrap() else {
            panic!("expected parsed options");
        };
        let config = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();

        assert!(!config.record);
    }

    #[test]
    fn live_view_defaults_on_and_no_tui_turns_it_off() {
        let config = resolve(
            CliOptions::default(),
            EnvOptions::default(),
            FileOptions::default(),
        )
        .unwrap();
        assert!(config.tui);
        let ParsedCli::Options(cli) = parse_args(["--no-tui".to_owned()]).unwrap() else {
            panic!("expected options");
        };
        let config = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();
        assert!(!config.tui);
    }

    #[test]
    fn dummy_mode_is_opt_in_and_can_be_configured() {
        let passive = resolve(
            CliOptions::default(),
            EnvOptions::default(),
            FileOptions::default(),
        )
        .unwrap();
        assert!(!passive.dummy);

        let ParsedCli::Options(cli) = parse_args(["--dummy".to_owned()]).unwrap() else {
            panic!("expected parsed options");
        };
        let dummy = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();
        assert!(dummy.dummy);
    }

    #[test]
    fn targeting_is_on_by_default_and_oracle_map_requires_an_explicit_flag() {
        let passive = resolve(
            CliOptions::default(),
            EnvOptions::default(),
            FileOptions::default(),
        )
        .unwrap();
        assert!(passive.targeting);
        assert!(!passive.oracle_map_for_policy);

        let ParsedCli::Options(cli) = parse_args(["--no-target"].map(str::to_owned)).unwrap()
        else {
            panic!("expected parsed options");
        };
        let observer = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();
        assert!(!observer.targeting);

        let ParsedCli::Options(cli) =
            parse_args(["--target", "--oracle-map"].map(str::to_owned)).unwrap()
        else {
            panic!("expected parsed options");
        };
        let config = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();
        assert!(config.targeting);
        assert!(config.oracle_map_for_policy);
    }

    #[test]
    fn multiple_clients_are_allowed_for_remote_hosts_with_the_same_cap() {
        let ParsedCli::Options(cli) = parse_args(["--clients", "2"].map(str::to_owned)).unwrap()
        else {
            panic!("expected parsed options");
        };
        let config = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();
        assert_eq!(config.clients, 2);

        let ParsedCli::Options(cli) =
            parse_args(["--host", "example.com", "--clients", "2"].map(str::to_owned)).unwrap()
        else {
            panic!("expected parsed options");
        };
        let config = resolve(cli, EnvOptions::default(), FileOptions::default()).unwrap();
        assert_eq!(config.clients, 2);
        assert!(!is_loopback_host(&config.host));

        let ParsedCli::Options(cli) = parse_args(["--clients", "17"].map(str::to_owned)).unwrap()
        else {
            panic!("expected parsed options");
        };
        assert!(resolve(cli, EnvOptions::default(), FileOptions::default()).is_err());
    }

    #[test]
    fn dummies_join_beside_the_clients_within_the_shared_cap() {
        let config = |args: &[&str]| {
            let ParsedCli::Options(cli) =
                parse_args(args.iter().map(|arg| (*arg).to_owned())).unwrap()
            else {
                panic!("expected parsed options");
            };
            resolve(cli, EnvOptions::default(), FileOptions::default())
        };
        assert_eq!(config(&[]).unwrap().dummies, 0);
        let mixed = config(&["--clients", "3", "--dummies", "4"]).unwrap();
        let alias = config(&["--clients", "3", "--dummys", "4"]).unwrap();
        assert_eq!(alias.dummies, mixed.dummies);
        assert_eq!((mixed.clients, mixed.dummies, mixed.dummy), (3, 4, false));
        // One real client keeps its solo opening, however many dummies join it.
        assert!(
            config(&["--dummies", "4"])
                .unwrap()
                .supports_sparse_opening()
        );
        assert!(config(&["--clients", "12", "--dummies", "4"]).is_ok());
        assert!(config(&["--clients", "12", "--dummies", "5"]).is_err());
    }

    #[test]
    fn learning_the_planet_count_is_opt_in_from_any_source() {
        let resolve_with = |cli: &[&str], env: Option<&str>, file: &str| {
            let ParsedCli::Options(cli) = parse_args(cli.iter().map(|a| a.to_string())).unwrap()
            else {
                panic!("expected parsed options");
            };
            let env = EnvOptions {
                learn_planets: env.map(str::to_owned),
                ..EnvOptions::default()
            };
            resolve(cli, env, toml::from_str(file).unwrap())
                .unwrap()
                .learn_planets
        };
        assert!(!resolve_with(&[], None, ""));
        assert!(resolve_with(&["--learn-planets"], Some("false"), ""));
        assert!(resolve_with(&[], Some("1"), "learn_planets = false\n"));
        assert!(resolve_with(&[], None, "learn_planets = true\n"));
    }

    #[test]
    fn carrying_the_learned_count_is_on_unless_switched_off() {
        let resolve_with = |args: &[&str], env: Option<&str>, file: &str| {
            let ParsedCli::Options(cli) = parse_args(args.iter().map(|a| a.to_string())).unwrap()
            else {
                panic!("expected run options");
            };
            let env = EnvOptions {
                carry_planets: env.map(str::to_owned),
                ..EnvOptions::default()
            };
            resolve(cli, env, toml::from_str(file).unwrap())
                .unwrap()
                .carry_planets
        };
        assert!(resolve_with(&[], None, ""));
        assert!(!resolve_with(&["--no-carry-planets"], Some("true"), ""));
        assert!(!resolve_with(&[], Some("0"), "carry_planets = true\n"));
        assert!(!resolve_with(&[], None, "carry_planets = false\n"));
    }

    #[test]
    fn planet_count_is_optional_and_within_the_server_range() {
        let default = resolve(
            CliOptions::default(),
            EnvOptions::default(),
            FileOptions::default(),
        )
        .unwrap();
        assert_eq!(default.planets, None);
        let ParsedCli::Options(cli) = parse_args(["--planets", "26"].map(str::to_owned)).unwrap()
        else {
            panic!("expected parsed options");
        };
        let file: FileOptions = toml::from_str("planets = 22\n").unwrap();
        assert_eq!(
            resolve(cli, EnvOptions::default(), file).unwrap().planets,
            Some(26)
        );
        let file: FileOptions = toml::from_str("planets = 22\n").unwrap();
        assert_eq!(
            resolve(CliOptions::default(), EnvOptions::default(), file)
                .unwrap()
                .planets,
            Some(22)
        );
        let ParsedCli::Options(cli) = parse_args(["--planets", "65"].map(str::to_owned)).unwrap()
        else {
            panic!("expected parsed options");
        };
        assert!(resolve(cli, EnvOptions::default(), FileOptions::default()).is_err());
    }

    #[test]
    fn parses_toml_configuration() {
        let file: FileOptions = toml::from_str(
            "host = 'localhost'\nport = 3495\nname = 'Turing'\nrecord = false\ndummy = true\n",
        )
        .unwrap();
        let config = resolve(CliOptions::default(), EnvOptions::default(), file).unwrap();

        assert_eq!(config.host, "localhost");
        assert_eq!(config.port, 3495);
        assert_eq!(config.name, "Turing");
        assert!(!config.record);
        assert!(config.dummy);
    }
}
