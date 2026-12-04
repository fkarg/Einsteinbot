#!/bin/bash
# Paced-replay panel: run `devtool schedule --opening-quality` for every arm on every world,
# REPS times, rotating the arm order per world and repeat, and append one JSON line per run:
#   {"arm": NAME, "rep": N, "load": 1-min load, "world_arg": SPEC, "r": <schedule summary>}
# Compare arms with scripts/paired_compare.py. Waits for the 1-minute load to drop below
# MAX_LOAD before each world's group of arms.
#
# Usage: scripts/paced_panel.sh OUT.jsonl REPS NAME=DEVTOOL [NAME=DEVTOOL ...]
#   WORLDS   space-separated world specs (default: the standard panel below)
#   DB       capture database (default: einsteinbot.sqlite3 in the main checkout)
#   SCHEDULE extra schedule options (default: --paths 32 --period-ms 85 --threads 6)
#   MAX_LOAD (default 4)
set -u
if [ $# -lt 3 ]; then
  sed -n 2,13p "$0"
  exit 2
fi
OUT=$1
REPS=$2
shift 2
ARMS=("$@")
DEFAULT_WORLDS="synth:34021:24 synth:34023:24 $(for s in $(seq 35411 35418) $(seq 36001 36014); do printf 'synth:%s:24 ' "$s"; done)\
capture:186 capture:187 capture:12:1 capture:16:0 capture:18:1 capture:23:1 capture:28:0 capture:29:0 \
capture:45:0 capture:60:0 capture:76:0 capture:84:0 capture:90:0 capture:96:0 capture:181:0 capture:185:0"
WORLDS=${WORLDS:-$DEFAULT_WORLDS}
DB=${DB:-$(cd "$(dirname "$0")/.." && git worktree list --porcelain | awk 'NR==1{print $2}')/einsteinbot.sqlite3}
SCHEDULE=${SCHEDULE:-"--paths 32 --period-ms 85 --threads 6"}
MAX_LOAD=${MAX_LOAD:-4}
N=${#ARMS[@]}
quiet() {
  while ! awk -v l="$(sysctl -n vm.loadavg | awk '{print $2}')" -v m="$MAX_LOAD" 'BEGIN{exit !(l<m)}'; do
    sleep 10
  done
}
for rep in $(seq 1 "$REPS"); do
  i=0
  for w in $WORLDS; do
    i=$((i + 1))
    quiet
    load=$(sysctl -n vm.loadavg | awk '{print $2}')
    for k in $(seq 0 $((N - 1))); do
      # Rotate the order, and reverse it on alternate worlds, so no arm always runs first.
      if [ $(((rep + i) % 2)) -eq 0 ]; then idx=$(((rep + i + k) % N)); else idx=$(((rep + i - k + N) % N)); fi
      name=${ARMS[$idx]%%=*}
      bin=${ARMS[$idx]#*=}
      # shellcheck disable=SC2086
      line=$("$bin" schedule --world "$w" $SCHEDULE --opening-quality --db "$DB" 2>/dev/null | tail -1)
      [ -n "$line" ] && echo "{\"arm\":\"$name\",\"rep\":$rep,\"load\":$load,\"world_arg\":\"$w\",\"r\":$line}" >> "$OUT"
    done
  done
done
