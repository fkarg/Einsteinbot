#!/usr/bin/env bash
# Prepares the paired-game harness on the compute host. Run from the Einsteinbot checkout:
#   scripts/harness/deploy.sh ARM=REV [ARM=REV ...]
# for example `scripts/harness/deploy.sh new=main old=d9274f4`.
#
# On $HOST (default jolly) under $ROOT (default /tmp/einstein-harness) it builds:
#   server/nw         NewtonWars referee fork ($NW_FORK, default NewtonWars-fork next to the
#                     main Einsteinbot checkout, commit $NW_REV, default df56f06 = da43e8f
#                     wall-clock pacing + referee log, port, seed and pause options) with
#                     nw-reseed.patch applied: every round reseeds from the seed.
#   bin/<ARM>         einsteinbot, dev profile, one source clone and target dir per arm.
#   bots/nwbot.py     NewtonWars sample bot taking host, port, name and a random seed.
#   bots/newton-bot   Savo2610/newton-bot at $NEWTON_REV (default 90f07b9, the P27 tournament's).
#   harness/          these scripts.
# Nothing outside $ROOT is touched. Builds run under nice with $JOBS jobs (default 12).
set -euo pipefail
HOST=${HOST:-jolly}
ROOT=${ROOT:-/tmp/einstein-harness}
NW_FORK=${NW_FORK:-$(git rev-parse --path-format=absolute --git-common-dir)/../../NewtonWars-fork}
NW_REV=${NW_REV:-df56f06}
JOBS=${JOBS:-12}
NEWTON_REV=${NEWTON_REV:-90f07b9}
HERE=$(cd "$(dirname "$0")" && pwd)
[ $# -ge 1 ] || { echo "usage: $0 ARM=REV [ARM=REV ...]" >&2; exit 2; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git bundle create -q "$tmp/einsteinbot.bundle" --all
git -C "$NW_FORK" archive --format=tar "$NW_REV" > "$tmp/nw.tar"
ssh "$HOST" "mkdir -p $ROOT/harness $ROOT/bin $ROOT/bots $ROOT/runs"
scp -q "$tmp/einsteinbot.bundle" "$tmp/nw.tar" "$HOST:$ROOT/"
scp -q "$HERE"/*.py "$HERE"/*.patch "$HOST:$ROOT/harness/"

arms=""
for spec in "$@"; do
  arm=${spec%%=*}
  rev=$(git rev-parse --verify "${spec#*=}^{commit}")
  arms="$arms $arm=$rev"
done

ssh "$HOST" ROOT="$ROOT" JOBS="$JOBS" NEWTON_REV="$NEWTON_REV" ARMS="'$arms'" bash -s <<'REMOTE'
set -euo pipefail
cd "$ROOT"
rm -rf server && mkdir server && tar -xf nw.tar -C server
cd server
patch -p1 -s < ../harness/nw-reseed.patch
cat > shell.nix <<'NIX'
{ pkgs ? import <nixpkgs> {} }:
pkgs.mkShell { packages = with pkgs; [ gcc freeglut libGL libGLU ]; }
NIX
nix-shell --run "sh build-linux.sh" > build.log 2>&1 || { cat build.log; exit 1; }
sed -e 's/s.connect(("192.168.2.123", 3490))/s.connect((sys.argv[1], int(sys.argv[2])))/' \
    -e 's/bytes("n Stupobot\\n"/bytes("n %s\\n" % sys.argv[3]/' \
    -e 's/^    angle = random.uniform/    random.seed(int(sys.argv[4]))\n    angle = random.uniform/' \
    bots/nwbot.py > "$ROOT/bots/nwbot.py"
grep -q 'sys.argv\[4\]' "$ROOT/bots/nwbot.py" && grep -q 'sys.argv\[3\]' "$ROOT/bots/nwbot.py" \
  && grep -q 'int(sys.argv\[2\])' "$ROOT/bots/nwbot.py"
cd "$ROOT"
[ -d bots/newton-bot/.git ] || git clone -q https://github.com/Savo2610/newton-bot bots/newton-bot
git -C bots/newton-bot checkout -q --detach "$NEWTON_REV"
for spec in $ARMS; do
  arm=${spec%%=*}; rev=${spec#*=}
  [ -d "src-$arm/.git" ] || git clone -q einsteinbot.bundle "src-$arm"
  git -C "src-$arm" fetch -q "$ROOT/einsteinbot.bundle" '+refs/*:refs/bundle/*'
  git -C "src-$arm" checkout -q --detach "$rev"
  (cd "src-$arm" && CARGO_TARGET_DIR="$ROOT/target-$arm" nice cargo build -q -j "$JOBS" --bin einsteinbot)
  cp "target-$arm/debug/einsteinbot" "bin/$arm"
  echo "$rev" > "bin/$arm.rev"
  echo "built $arm at $rev"
done
REMOTE
