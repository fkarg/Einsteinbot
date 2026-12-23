#!/usr/bin/env python3
"""Write the queue-experiments line-ups of docs/jolly-queue.md for NeumannWars' tournament runner.

    python3 rosters.py EINSTEINBOT GRAVITOAST OUT_DIR

EINSTEINBOT is a release build of the queue-experiments branch: every arm is a setting of that build.
"""
import json
import sys
from pathlib import Path

ARMS = {
    "base": {},
    "speed3": {"excess_speed_ticks": 3.0},
    "speed4": {"excess_speed_ticks": 4.0},
}


def main():
    bot, gravitoast, out = (Path(arg).resolve() for arg in sys.argv[1:4])
    out.mkdir(parents=True, exist_ok=True)
    for arm, settings in ARMS.items():
        (out / f"{arm}.json").write_text(json.dumps(settings))

    def player(name, arm):
        return {"name": name, "argv": [
            str(bot), "--host", "127.0.0.1", "--port", "{port}", "--name", "{name}", "--no-tui",
            "--targeting-settings", str(out / f"{arm}.json"), "--db-path", "{out}/{name}.sqlite3"]}

    toasts = [{"name": name, "argv": [str(gravitoast), "127.0.0.1", "--port", "{port}", "--name", "{name}"]}
              for name in ("ToastA", "ToastB")]
    lineups = {arm: [player("BaseA", "base"), player("BaseB", "base"), player("VarA", arm), player("VarB", arm)]
               for arm in ("speed3", "speed4")}
    lineups["speed4-gravitoast"] = [player("BaseA", "base"), player("VarA", "speed4"), *toasts]
    for name, players in lineups.items():
        (out / f"roster-{name}.json").write_text(json.dumps(players))


if __name__ == "__main__":
    main()
