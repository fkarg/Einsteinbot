#!/usr/bin/env python3
"""Write the line-ups of docs/jolly-queue.md for NeumannWars' tournament runner.

    python3 rosters.py EINSTEINBOT GRAVITOAST OUT_DIR

EINSTEINBOT is a release build of the flight-survival branch: every arm is a setting of that build.
"""
import json
import sys
from pathlib import Path

ARMS = {
    "scaled": {},
    "off": {"min_flight_survival": 0.0},
    "cutoff90": {"min_flight_survival": 0.0, "max_simulation_ticks": 90},
    # About 75 and 110 ticks where 0.185 gives 90.
    "tight": {"min_flight_survival": 0.255},
    "loose": {"min_flight_survival": 0.119},
    "lobby-pace": {"own_pace_share": 0.0},
}
# name: (Base arm, Var arm, extra players)
LINEUPS = {
    "1-scaled": ("off", "scaled", None),
    "2-cutoff": ("cutoff90", "scaled", None),
    "3-gravitoast": ("off", "scaled", "gravitoast"),
    "4-tight": ("scaled", "tight", None),
    "4-loose": ("scaled", "loose", None),
    "5-uneven": ("scaled", "lobby-pace", "dummies"),
}


def main():
    bot, gravitoast, out = (Path(arg).resolve() for arg in sys.argv[1:4])
    out.mkdir(parents=True, exist_ok=True)
    for arm, settings in ARMS.items():
        (out / f"{arm}.json").write_text(json.dumps(settings))

    def einstein(name, arm, *extra):
        argv = [str(bot), "--host", "127.0.0.1", "--port", "{port}", "--name", "{name}", "--no-tui",
                "--targeting-settings", str(out / f"{arm}.json"), "--db-path", "{out}/{name}.sqlite3", *extra]
        return {"name": name, "argv": argv}

    for lineup, (base, var, others) in LINEUPS.items():
        if others == "gravitoast":
            players = [einstein("BaseA", base), einstein("VarA", var)]
            players += [{"name": name, "argv": [str(gravitoast), "127.0.0.1", "--port", "{port}", "--name", "{name}"]}
                        for name in ("ToastA", "ToastB")]
        else:
            players = [einstein("BaseA", base), einstein("BaseB", base), einstein("VarA", var), einstein("VarB", var)]
            if others == "dummies":
                players += [einstein(name, base, "--dummy", "--no-record") for name in ("DummyA", "DummyB")]
        (out / f"roster-{lineup}.json").write_text(json.dumps(players))


if __name__ == "__main__":
    main()
