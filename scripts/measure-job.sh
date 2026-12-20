#!/usr/bin/env bash
# One measured run of a CI job's cargo commands, on LLVM or on Cranelift, in a fresh target directory: the build and
# the test run timed apart, and the tests' results kept to compare by name.
#
#   measure-job.sh <llvm|clif> <run> '<build command>' '<test command>'
#
# Run it in the directory the CI step runs in, with the step's environment and toolchain. Both commands start with
# `cargo`; under `clif` that becomes `brrrlift cargo` (BRRRLIFT, default `brrrlift`; `brrrlift install` first). Run
# `llvm` and `clif` alternately, three times each. It prints one tab-separated line and leaves the logs in
# $MEASURE_OUT (default ./measure-out): <variant>-<run>.build.log and <variant>-<run>.test.log.
# The line: variant, run, build seconds, test seconds, the two exit codes, target MB, how long a fixed 400 MB hash
# took (a drift check: if it moves between runs, so does the machine), host.
#
#   scripts/measure-job.sh llvm 1 'cargo nextest run --locked --cargo-profile ci --no-run' 'cargo nextest run --locked --cargo-profile ci'
set -uo pipefail

[ $# -eq 4 ] || { sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 64; }
variant=$1 run=$2 build=$3 test=$4
case $variant in llvm | clif) ;; *) echo "measure-job: the variant is llvm or clif, not $variant" >&2; exit 64 ;; esac

out=${MEASURE_OUT:-measure-out}
mkdir -p "$out"
target=$(mktemp -d "${TMPDIR:-/tmp}/measure-target.XXXXXX")
trap 'rm -rf "$target"' EXIT
export CARGO_TARGET_DIR=$target
unset RUSTC_WRAPPER
if [ "$variant" = clif ]; then
  wrap() { printf '%s' "${1/#cargo /${BRRRLIFT:-brrrlift} cargo }"; }
  build=$(wrap "$build") test=$(wrap "$test")
fi

now() { date +%s.%N; }
t0=$(now)
head -c 400000000 /dev/zero | sha256sum >/dev/null
t1=$(now)
bash -c "$build" >"$out/$variant-$run.build.log" 2>&1
build_exit=$?
t2=$(now)
bash -c "$test" >"$out/$variant-$run.test.log" 2>&1
test_exit=$?
t3=$(now)
printf '%s\t%s\tbuild=%.1f\ttest=%.1f\tbuild_exit=%s\ttest_exit=%s\ttarget_mb=%s\thash=%.2f\t%s\n' \
  "$variant" "$run" "$(awk "BEGIN { print $t2 - $t1 }")" "$(awk "BEGIN { print $t3 - $t2 }")" "$build_exit" "$test_exit" \
  "$(du -sm "$target" | cut -f1)" "$(awk "BEGIN { print $t1 - $t0 }")" "$(uname -sm)"
[ "$build_exit" -eq 0 ] && [ "$test_exit" -eq 0 ]
