"""Cross-check primary outcomes and join to independently aimed backups."""

import json
import statistics as s
import sys
from pathlib import Path

from multi_wait import score


def report(panel, policy, corrected, ledger):
    recovered = lost = offers = savings = 0
    costs = []
    outcomes = []
    matches = []
    for group in panel:
        menu = []
        gain = 0
        for r, reference in group:
            extra = 0
            baseline = r["choices"][0]
            impact = r["actual"][0]
            if policy == "always" or (
                policy == "disagree" and baseline[2][1] != r["predicted"]
            ):
                arm = reference[corrected]
                costs.append(arm["us"] / 1000)
                extra = round(costs[-1] * 0.06)
                c = arm["choice"]
                if c and c["victim"] is not None and c["v"] <= baseline[0]:
                    offers += 1
                    savings += baseline[0] - c["v"]
                    diff = int(c["actual_victim"] is not None) - int(
                        impact[0] is not None
                    )
                    recovered += diff > 0
                    lost += diff < 0
                    gain += diff
                    baseline = [c["v"]]
                    impact = [c["actual_victim"], c["actual_ticks"]]
            menu.append((reference["clock"], baseline, impact, extra))
        outcomes.append(gain)
        matches.append(menu)
    print(
        policy,
        corrected,
        len(costs),
        s.median(costs) if costs else None,
        offers,
        recovered,
        lost,
        savings,
        s.median(outcomes),
        s.mean(outcomes),
        s.stdev(outcomes),
        min(outcomes),
        max(outcomes),
        sum(x > 0 for x in outcomes),
        sum(x < 0 for x in outcomes),
    )
    if ledger:
        assert len(ledger) == len(panel)
        scenarios = [("base", False, False)]
        if policy == "base":
            scenarios = [
                (mode, bonus, False)
                for mode in ("base", "disagree", "none_agree", "reserve")
                for bonus in (False, True)
            ]
        else:
            scenarios.append(("base", False, True))
        for mode, bonus, charge in scenarios:
            for delay in (1, 6, 12):
                results = []
                for g, menu in zip(ledger, matches):
                    slots = [
                        (
                            round((t - g["start"]) * 0.06),
                            cmd,
                            hit,
                            extra if charge else 0,
                        )
                        for t, cmd, hit, extra in menu
                    ]
                    results.append(score(g, slots, mode, delay, bonus))
                print(mode, bonus, charge, delay, list(map(sum, zip(*results))))


if __name__ == "__main__":
    panel = []
    for file in sorted(Path(sys.argv[1]).glob("*.jsonl"), key=lambda f: int(f.stem)):
        source = {
            r["seq"]: r
            for r in map(
                json.loads, (Path(sys.argv[2]) / file.name).read_text().splitlines()
            )
        }
        group = []
        for r in map(json.loads, file.read_text().splitlines()):
            ref = source[r["seq"]]
            c = ref["fresh"]["choice"]
            assert r["n"] == ref["n"]
            assert (c is None) == ("choices" not in r)
            if c is not None:
                assert r["actual"][0] == [c["actual_victim"], c["actual_ticks"]]
                assert r["choices"][0][0] == c["v"] and r["predicted"] == c["victim"]
                if r["n"] < 60:
                    group.append((r, ref))
        panel.append(group)
    ledger = json.loads(Path(sys.argv[3]).read_text()) if len(sys.argv) > 3 else None
    report(panel, "base", "fresh", ledger)
    for k in ("extend", "extend_corrected", "shell", "base_corrected"):
        for policy in ("always", "disagree"):
            report(panel, policy, k, ledger)
