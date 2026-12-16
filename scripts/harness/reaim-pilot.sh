#!/usr/bin/env bash
# On Jolly, set HARNESS_ROOT to an isolated paired-game harness with bin/baseline,
# bin/bearing, bin/bracket and their .rev files. The latter two binaries wrap
# `devtool play-reaim bearing|bracket` from the candidate build.
# Usage: HARNESS_ROOT=/tmp/... bash scripts/harness/reaim-pilot.sh OUT SEED_BASE [one-core|four-core]
set -euo pipefail
: "${HARNESS_ROOT:?Set HARNESS_ROOT to the prepared paired-game harness}"
out=${1:?Pass a new output directory}
seed=${2:?Pass a fresh seed base}
here=$(cd "$(dirname "$0")" && pwd)
profile=${3:-one-core}
case "$profile" in
    one-core) focal=1; opponents=1; concurrent=2; pairs=6; roundtime=90 ;;
    four-core) focal=4; opponents=2; concurrent=1; pairs=2; roundtime=90 ;;
    *) printf 'Unknown CPU profile: %s\n' "$profile" >&2; exit 2 ;;
esac
mkdir "$out"

run_arm() {
    local arm=$1 cores=$2 port=$3 display=$4
    python3 "$here/pairs.py" --arm baseline --arm "$arm" \
        --opponent baseline --opponents einstein,einstein,einstein \
        --focal-cores "$focal" --opponent-cores "$opponents" --cores "$cores" \
        --concurrent "$concurrent" --random-seat --pairs "$pairs" --rounds 1 \
        --roundtime "$roundtime" --rate 8 \
        --seed-base "$seed" --base-port "$port" --display-base "$display" \
        --out "$out/$arm"
    python3 "$here/metrics.py" "$out/$arm" --phases "0,20,$roundtime" > "$out/$arm.jsonl"
    PYTHONPATH="$here" PYTHONDONTWRITEBYTECODE=1 python3 - "$out/$arm.jsonl" "$arm" "$pairs" <<'PY'
import json
import sys

from analyze import pairing

path, arm, n = sys.argv[1:]
n = int(n)
with open(path) as source:
    rows = [json.loads(line) for line in source]
if len(rows) != 2 * n or pairing(rows, "baseline", arm) != {"1": [n, n, n]}:
    sys.exit(f"{path}: expected {n} complete pairs with matching layouts and spawns")
PY
    python3 "$here/analyze.py" "$out/$arm.jsonl" --base baseline --arm "$arm" \
        --metric kills_per_min --metric points_per_min --metric kills_per_deliberate_launch \
        > "$out/$arm-summary.txt"
    python3 "$here/reaim-metrics.py" "$out/$arm" > "$out/$arm-reaim.jsonl"
}

# Twelve physical cores per four-core pair leave room for one pair at a time.
# Both arms share the same fresh layouts.
if [ "$profile" = four-core ]; then
    run_arm bearing 0-5,8-13 46340 340 > "$out/bearing.log" 2>&1
    run_arm bracket 0-5,8-13 46350 350 > "$out/bracket.log" 2>&1
    exit
fi

# Each game gets two physical cores. The comparisons share six layouts.
run_arm bearing 0-7 46320 320 > "$out/bearing.log" 2>&1 &
bearing=$!
run_arm bracket 8-15 46330 330 > "$out/bracket.log" 2>&1 &
bracket=$!
status=0
wait "$bearing" || status=1
wait "$bracket" || status=1
exit "$status"
