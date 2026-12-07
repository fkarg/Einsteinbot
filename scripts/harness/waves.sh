#!/usr/bin/env bash
# Run on the Linux paired-game host with the referee server and sample bots set up.
# Set EINSTEINBOT_WAVE_FMM_LIBRARY to compare FMM with direct grid construction.
# bash scripts/harness/waves.sh --pairs 4 --concurrent 2 --random-seat \
#   --rounds 1 --roundtime 120 --seed-base 14000 --out /tmp/wave-pilot
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
if [ "${1:-}" = --help ] || [ "$#" -eq 0 ]; then
    echo "Compares progressive waves with Newton routes, or FMM with the same direct-built grid. Pass the paired harness options below except --arm."
    exec python3 scripts/harness/pairs.py --help
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cargo build --target-dir "$repo/target" --bin einsteinbot --bin devtool
cp target/debug/{einsteinbot,devtool} "$stage/"
if [ -n "${EINSTEINBOT_WAVE_FMM_LIBRARY:-}" ]; then
    cat > "$stage/direct" <<'WRAPPER'
#!/bin/sh
exec "$(dirname "$0")/devtool" play-wave --direct-grid "$@"
WRAPPER
    cat > "$stage/fmm" <<'WRAPPER'
#!/bin/sh
export OMP_NUM_THREADS=1
exec "$(dirname "$0")/devtool" play-wave --fmm-library "$EINSTEINBOT_WAVE_FMM_LIBRARY" "$@"
WRAPPER
    chmod +x "$stage/direct" "$stage/fmm"
    git rev-parse HEAD > "$stage/direct.rev"
    cp "$stage/direct.rev" "$stage/fmm.rev"
    python3 scripts/harness/pairs.py --arm "direct=$stage/direct" --arm "fmm=$stage/fmm" "$@"
    exit
fi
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
