#!/usr/bin/env bash
# One measured run of a CI job's cargo commands, on LLVM, on Cranelift or mixed, in a fresh target directory: the build
# and the test run timed apart, and the tests' results kept to compare by name.
#
#   measure-job.sh <llvm|clif|mixed> <run> '<build command>' '<test command>' [<file to edit>]
#
# Run it in the directory the CI step runs in, with the step's environment and toolchain. Both commands start with
# `cargo`; under `clif` that becomes `brrrlift cargo --all-cranelift` (BRRRLIFT, default `brrrlift`; `brrrlift install`
# first), under `mixed` the same with `o0-only-wrapper.sh` inside, which keeps optimized crates on LLVM. Run the variants
# alternately, three times each at least. With a file to edit, it then appends one line of code to that file, runs the
# build command again, times that as the rebuild, and puts the file back (`git checkout`). It prints one tab-separated
# line and leaves the logs in $MEASURE_OUT (default ./measure-out): <variant>-<run>.build.log, .test.log and
# .rebuild.log.
# The line: variant, run, build seconds, test seconds, rebuild seconds, the exit codes, target MB, how long a fixed
# 400 MB hash took (a drift check: if it moves between runs, so does the machine), the 1-minute load before the run,
# host. A step that failed is reported with its exit code; its time is not a result.
#
#   scripts/measure-job.sh llvm 1 'cargo nextest run --locked --cargo-profile ci --no-run' 'cargo nextest run --locked --cargo-profile ci'
set -uo pipefail

[ $# -eq 4 ] || [ $# -eq 5 ] || { sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 64; }
variant=$1 run=$2 build=$3 test=$4 edit=${5:-}
case $variant in
  llvm) ;;
  clif) wrap="${BRRRLIFT:-brrrlift} cargo --all-cranelift " ;;
  mixed) wrap="RUSTC_WRAPPER=$(cd "$(dirname "$0")" && pwd)/o0-only-wrapper.sh ${BRRRLIFT:-brrrlift} cargo --all-cranelift " ;;
  *) echo "measure-job: the variant is llvm, clif or mixed, not $variant" >&2; exit 64 ;;
esac
if [ -n "$edit" ] && ! git diff --quiet -- "$edit" 2>/dev/null; then
  echo "measure-job: $edit has changes or is not in git: it is put back with git checkout after the rebuild" >&2
  exit 65
fi

out=${MEASURE_OUT:-measure-out}
mkdir -p "$out"
target=$(mktemp -d "${TMPDIR:-/tmp}/measure-target.XXXXXX")
trap 'rm -rf "$target"; [ -n "$edit" ] && git checkout -q -- "$edit"' EXIT
export CARGO_TARGET_DIR=$target
unset RUSTC_WRAPPER BRRRLIFT_ALL_CRANELIFT
if [ "$variant" != llvm ]; then
  build=${build/#cargo /$wrap} test=${test/#cargo /$wrap}
fi

now() { date +%s.%N; }
load=$(cut -d' ' -f1 /proc/loadavg 2>/dev/null || echo -)
t0=$(now)
head -c 400000000 /dev/zero | sha256sum >/dev/null
t1=$(now)
bash -c "$build" >"$out/$variant-$run.build.log" 2>&1
build_exit=$?
t2=$(now)
bash -c "$test" >"$out/$variant-$run.test.log" 2>&1
test_exit=$?
t3=$(now)
rebuild=- rebuild_exit=-
if [ -n "$edit" ]; then
  printf '\nconst _MEASURE_JOB_EDIT: u32 = %s;\n' "$(date +%s)" >>"$edit"
  t4=$(now)
  bash -c "$build" >"$out/$variant-$run.rebuild.log" 2>&1
  rebuild_exit=$?
  rebuild=$(awk "BEGIN { printf \"%.1f\", $(now) - $t4 }")
  git checkout -q -- "$edit"
fi
printf '%s\t%s\tbuild=%.1f\ttest=%.1f\trebuild=%s\tbuild_exit=%s\ttest_exit=%s\trebuild_exit=%s\ttarget_mb=%s\thash=%.2f\tload1=%s\t%s\n' \
  "$variant" "$run" "$(awk "BEGIN { print $t2 - $t1 }")" "$(awk "BEGIN { print $t3 - $t2 }")" "$rebuild" "$build_exit" "$test_exit" \
  "$rebuild_exit" "$(du -sm "$target" | cut -f1)" "$(awk "BEGIN { print $t1 - $t0 }")" "$load" "$(uname -sm)"
[ "$build_exit" -eq 0 ] && [ "$test_exit" -eq 0 ] && { [ "$rebuild_exit" = - ] || [ "$rebuild_exit" -eq 0 ]; }
