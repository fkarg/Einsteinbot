#!/usr/bin/env bash
# On the Linux paired-game host with the harness server and opponents already set up:
#   bash scripts/harness/short-angles.sh --pairs 3 --concurrent 3 --seed-base 9000 \
#     --opponents einstein,einstein,einstein --focal-cores 2 --opponent-cores 2 --cores 0-23 \
#     --random-seat --rounds 1 --roundtime 300 --out /tmp/short-angles-pilot
# Use long rounds to expose both arms to sustained budget pressure.
#   python3 scripts/harness/metrics.py /tmp/short-angles-pilot --phases 0,60,120,300 > /tmp/short-angles.jsonl
#   python3 scripts/harness/analyze.py /tmp/short-angles.jsonl --base full --arm budget
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
if [ "${1:-}" = --help ] || [ "$#" -eq 0 ]; then
    echo "Runs the full and budget-aware angle arms. Pass the paired harness options below except --arm."
    exec python3 scripts/harness/pairs.py --help
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cargo build --target-dir "$repo/target" --bin einsteinbot --bin devtool
cp target/debug/einsteinbot "$stage/budget"
cp target/debug/devtool "$stage/devtool"
cat > "$stage/full" <<'WRAPPER'
#!/usr/bin/env bash
exec "$(dirname "$0")/devtool" play-full-angles "$@"
WRAPPER
chmod +x "$stage/full"
git rev-parse HEAD > "$stage/full.rev"
cp "$stage/full.rev" "$stage/budget.rev"
python3 scripts/harness/pairs.py --arm "full=$stage/full" --arm "budget=$stage/budget" "$@"
