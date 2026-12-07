#!/usr/bin/env bash
# Profiles examples/bench.rs with samply and prints where the time goes, by source
# line (inlined functions included). Arguments go to the bench example:
#
#   scripts/profile.sh FILE.s --runs 12
#
# Needs samply (cargo install samply; run `samply setup` once) and macOS (atos,
# dsymutil). The build goes into target/profile so it does not disturb target/.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR=target/profile CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
cargo build --release --example bench
exe=target/profile/release/examples/bench
dsymutil "$exe" 2>/dev/null
out=target/profile/profile.json.gz
samply record --save-only --no-open --unstable-presymbolicate -r 2000 -o "$out" -- "$exe" "$@"
python3 scripts/prof_report.py "$out" "$exe"
