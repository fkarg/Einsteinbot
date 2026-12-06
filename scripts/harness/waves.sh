#!/usr/bin/env bash
# Run on the Linux paired-game host with the referee server and sample bots set up.
# bash scripts/harness/waves.sh --pairs 4 --concurrent 2 --random-seat \
#   --rounds 1 --roundtime 120 --seed-base 14000 --out /tmp/wave-pilot
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
if [ "${1:-}" = --help ] || [ "$#" -eq 0 ]; then
    echo "Compares progressive waves with Newton prepared routes. Pass the paired harness options below except --arm."
    exec python3 scripts/harness/pairs.py --help
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cargo build --target-dir "$repo/target" --bin einsteinbot --bin devtool
cp target/debug/{einsteinbot,devtool} "$stage/"
cat > "$stage/newton" <<'WRAPPER'
#!/bin/sh
exec "$(dirname "$0")/einsteinbot" --precompute-targets "$@"
WRAPPER
cat > "$stage/wave" <<'WRAPPER'
#!/bin/sh
exec "$(dirname "$0")/devtool" play-wave "$@"
WRAPPER
chmod +x "$stage/newton" "$stage/wave"
git rev-parse HEAD > "$stage/newton.rev"
cp "$stage/newton.rev" "$stage/wave.rev"
python3 scripts/harness/pairs.py --arm "newton=$stage/newton" --arm "wave=$stage/wave" "$@"
