#!/usr/bin/env python3
"""Write line-ups that play two Einsteinbot builds against each other, for NeumannWars' tournament runner.

    python3 builds.py BASE VAR GRAVITOAST OUT_DIR
"""
import json
import sys
from pathlib import Path


def main():
    base, var, gravitoast, out = (Path(arg).resolve() for arg in sys.argv[1:5])
    out.mkdir(parents=True, exist_ok=True)

    def player(name, bot):
        return {"name": name, "argv": [str(bot), "--host", "127.0.0.1", "--port", "{port}", "--name", "{name}",
                                       "--no-tui", "--db-path", "{out}/{name}.sqlite3"]}

    toasts = [{"name": name, "argv": [str(gravitoast), "127.0.0.1", "--port", "{port}", "--name", "{name}"]}
              for name in ("ToastA", "ToastB")]
    lineups = {
        "builds": [player("BaseA", base), player("BaseB", base), player("VarA", var), player("VarB", var)],
        "builds-gravitoast": [player("BaseA", base), player("VarA", var), *toasts],
    }
    for name, players in lineups.items():
        (out / f"roster-{name}.json").write_text(json.dumps(players))


if __name__ == "__main__":
    main()
