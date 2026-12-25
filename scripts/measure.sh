#!/usr/bin/env bash
# The README's build-time table: a repository's four build steps, on LLVM and on Cranelift, with perf-report's verdict
# for each step.
#
#   measure.sh [options] <repository: URL or path> <commit>
#     --edit FILE       a file the one-line change goes in, once per file (needed unless the repository is simee)
#     --runs N          runs of each variant (default 6; perf-report compares 20 at most)
#     --variants LIST   comma-separated, llvm first (default llvm,clif)
#     --out DIR         the reports and logs (default ./measure-out/<repository>-<commit>); must hold no report yet
#
# The variants: `llvm` is plain cargo, `clif` is `brrrlift cargo --all-cranelift`, `mixed` the same with
# `o0-only-wrapper.sh` inside, which keeps the packages the profile optimizes on LLVM.
#
# One run, in a fresh target directory: `cargo build --workspace` from nothing, the first `cargo nextest run
# --workspace --no-run` after it, `cargo build --workspace` after one line more in each --edit file, and `cargo check
# --workspace --all-targets`. Each variant runs once a round, in an order left to chance, after one check of each that
# doesn't count and fills the file cache. The repository is cloned: yours isn't touched. Run nothing beside it.
#
# It writes one perf-report report for each run, <variant>-<run>.json, and prints `perf-report compare`'s answer for
# each variant against llvm, also kept as compare-<variant>.txt. A step that fails ends it with exit 1, no report of
# that run and no comparison.
#
# Needs jq, perl, cargo-nextest, perf-report (`cargo install --locked --git https://github.com/tinkworks/perf-report`)
# and brrrlift with the backend of the repository's toolchain (`brrrlift install`, run there). BRRRLIFT and PERF_REPORT
# name other binaries.
#
#   scripts/measure.sh https://github.com/auto-mobile-oss/simee 5a0a56b9c992
set -euo pipefail
export LC_ALL=C

usage() { sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 64; }
die() { echo "measure: $2" >&2; exit "$1"; }

edits=() runs=6 variants=llvm,clif out=
while [ $# -gt 0 ]; do
  case $1 in
    --edit | --runs | --variants | --out)
      [ $# -ge 2 ] || usage
      case $1 in
        --edit) edits+=("$2") ;;
        --runs) runs=$2 ;;
        --variants) variants=$2 ;;
        --out) out=$2 ;;
      esac
      shift 2
      ;;
    -*) usage ;;
    *) break ;;
  esac
done
[ $# -eq 2 ] || usage
repo=$1 commit=$2 name=$(basename "$1" .git)

[[ $runs =~ ^([1-9]|1[0-9]|20)$ ]] || die 64 "--runs is 1 to 20, not $runs"
IFS=, read -ra order <<<"$variants"
[ "${order[0]:-}" = llvm ] && [ ${#order[@]} -ge 2 ] || die 64 "--variants starts with llvm and names one more, not $variants"
[ -z "$(printf '%s\n' "${order[@]}" | sort | uniq -d)" ] || die 64 "--variants names one twice: $variants"
for v in "${order[@]}"; do
  case $v in llvm | clif | mixed) ;; *) die 64 "a variant is llvm, clif or mixed, not $v" ;; esac
done
if [ ${#edits[@]} -eq 0 ]; then
  # A leaf crate and the one most others use, as in the README.
  [ "$name" = simee ] || die 64 "name a file for the one-line change with --edit"
  edits=(crates/sim-mcp/src/lib.rs crates/sim-core/src/lib.rs)
fi

brrrlift=$(command -v "${BRRRLIFT:-brrrlift}") || die 69 "no ${BRRRLIFT:-brrrlift}"
perf_report=$(command -v "${PERF_REPORT:-perf-report}") || die 69 "no ${PERF_REPORT:-perf-report}"
for tool in jq perl git cargo cargo-nextest; do command -v "$tool" >/dev/null || die 69 "no $tool"; done
brrrlift=$(realpath "$brrrlift") perf_report=$(realpath "$perf_report")
here=$(cd "$(dirname "$0")" && pwd)

out=${out:-measure-out/$name-$commit}
mkdir -p "$out"
out=$(cd "$out" && pwd)
[ -z "$(find "$out" -maxdepth 1 -name '*.json')" ] || die 65 "$out holds reports already: name another --out"

work=$(mktemp -d "${TMPDIR:-/tmp}/measure.XXXXXX")
trap 'rm -rf "$work"' EXIT
git clone --quiet --no-checkout -- "$repo" "$work/src" || die 65 "can't clone $repo"
git -C "$work/src" checkout --quiet --detach "$commit" -- || die 65 "no commit $commit in $repo"
cd "$work/src"
for f in "${edits[@]}"; do
  { [ -f "$f" ] && git ls-files --error-unmatch -- "$f" >/dev/null 2>&1; } || die 65 "$f is not a file of $repo at $commit"
done

# Empty, not unset: that also turns off a wrapper in cargo's config, such as sccache, which brrrlift wouldn't run.
export RUSTC_WRAPPER=
unset BRRRLIFT_ALL_CRANELIFT BRRRLIFT_BACKEND BRRRLIFT_INNER_WRAPPER CARGO_BUILD_BUILD_DIR
backend=$("$brrrlift" path) || die 69 "no backend for this repository's compiler: run \`brrrlift install\` in it"
backend=$(basename "$(dirname "$backend")")

# on <variant> <cargo arguments...>
on() {
  local variant=$1
  shift
  case $variant in
    llvm) cargo "$@" ;;
    clif) "$brrrlift" cargo --all-cranelift "$@" ;;
    mixed) RUSTC_WRAPPER="$here/o0-only-wrapper.sh" "$brrrlift" cargo --all-cranelift "$@" ;;
  esac
}

# macOS's date has no fractions of a second.
now() { perl -MTime::HiRes=time -e 'printf "%.0f", time * 1e6'; }

# step <metric, or - for one that isn't timed> <cargo arguments...>: runs it for $variant and keeps its seconds.
step() {
  local metric=$1 start end us
  shift
  echo "== $metric: cargo $*" >>"$log"
  start=$(now)
  on "$variant" "$@" >>"$log" 2>&1 || die 1 "$variant, run $run: cargo $* failed: $log"
  end=$(now)
  [ "$metric" != - ] || return 0
  us=$((end - start))
  metrics+=("$(jq -n --arg name "$metric" --argjson us "$us" '{name: $name, value: ($us / 1e6), unit: "s", better: "lower"}')")
}

load() {
  if [ -r /proc/loadavg ]; then cut -d' ' -f1 /proc/loadavg; else sysctl -n vm.loadavg | tr -d '{}' | awk '{ print $1 }'; fi
}

# The kind of machine, in the words perf-report itself uses.
machine() {
  local os arch cpu cpus bytes
  arch=$(uname -m)
  [ "$arch" != arm64 ] || arch=aarch64
  if [ "$(uname -s)" = Darwin ]; then
    os=macos cpu=$(sysctl -n machdep.cpu.brand_string) cpus=$(sysctl -n hw.ncpu) bytes=$(sysctl -n hw.memsize)
  else
    os=linux cpus=$(nproc) bytes=$(($(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo) * 1024))
    # Arm's cpuinfo has no name for the model.
    cpu=$(sed -n 's/^model name[[:space:]]*: *//p' /proc/cpuinfo | sed -n 1p)
  fi
  jq -n --arg os "$os" --arg arch "$arch" --arg cpu "${cpu:-$arch}" --argjson cpus "$cpus" --argjson bytes "$bytes" \
    '{os: $os, arch: $arch, cpu: $cpu, cpus: $cpus, memory_gib: ($bytes / 1073741824 | round)}'
}
machine=$(machine)

{
  date -u '+%Y-%m-%d %H:%M UTC'
  jq -r '"\(.cpu), \(.cpus) CPUs, \(.memory_gib) GiB, \(.os) \(.arch)"' <<<"$machine"
  echo "$repo at $(git rev-parse HEAD)"
  echo "$(rustc --version), backend $backend, CARGO_INCREMENTAL=${CARGO_INCREMENTAL-unset}"
} | tee "$out/about.txt"

log=$out/fetch.log variant=llvm run=0
step - fetch --locked
export CARGO_TARGET_DIR=$work/target
# A build directory in cargo's config holds the compiled crates, outside the target directory that each run removes.
# Set only then: a build script that runs cargo inherits it.
dirs=$(cargo metadata --format-version 1 --no-deps --locked) || die 1 "cargo metadata failed"
if jq -e '(.build_directory // .target_directory) != .target_directory' <<<"$dirs" >/dev/null; then
  export CARGO_BUILD_BUILD_DIR=$CARGO_TARGET_DIR
fi
for variant in "${order[@]}"; do
  log=$out/warm-up-$variant.log
  step - check --workspace --locked
  rm -rf "$CARGO_TARGET_DIR"
done

place=0
for ((run = 1; run <= runs; run++)); do
  # Shuffle: a fixed order can keep step with the machine's own rhythm.
  for ((i = ${#order[@]} - 1; i > 0; i--)); do
    j=$((RANDOM % (i + 1))) swap=${order[i]}
    order[i]=${order[j]} order[j]=$swap
  done
  for variant in "${order[@]}"; do
    place=$((place + 1)) metrics=() log=$out/$variant-$run.log label="$variant, place $place, load $(load), backend $backend"
    step "clean build" build --workspace --locked
    step "first nextest --no-run" nextest run --workspace --no-run --locked
    for f in "${edits[@]}"; do
      # What putting the last file back made stale.
      step - build --workspace --locked
      printf '\n#[doc(hidden)] pub const _MEASURE_EDIT: u32 = %s;\n' "$place" >>"$f"
      step "rebuild, one line in $f" build --workspace --locked
      git checkout --quiet -- "$f"
    done
    step "check" check --workspace --all-targets --locked
    printf '%s\n' "${metrics[@]}" | jq -s --argjson machine "$machine" --arg label "$label" \
      '{version: 1, machine: ($machine + {label: $label}), metrics: .}' >"$work/report"
    mv "$work/report" "$out/$variant-$run.json"
    jq -r --arg run "$variant $run" '$run + ": " + ([.metrics[] | "\(.name) \(.value * 10 | round / 10) s"] | join(", "))' "$out/$variant-$run.json"
    rm -rf "$CARGO_TARGET_DIR"
  done
done

IFS=, read -ra order <<<"$variants"
for variant in "${order[@]:1}"; do
  main=() change=()
  for ((run = 1; run <= runs; run++)); do main+=("$out/llvm-$run.json") change+=("$out/$variant-$run.json"); done
  printf '\n%s against llvm:\n' "$variant"
  "$perf_report" compare --main "${main[@]}" --change "${change[@]}" | tee "$out/compare-$variant.txt"
done
