#!/usr/bin/env bash
# Runs repositories' tests with LLVM and with brrrlift's Cranelift backend, and compares them test by test, by name.
#
#   corpus.sh run [NAME...]   run each repository in the list (or only those named); a finished one is kept, not rerun
#   corpus.sh report          the table of every finished repository, as Markdown
#   corpus.sh intrinsics      every "is not yet supported" name in the Cranelift builds, by repository and crate
#
# The list (CORPUS_LIST, default scripts/corpus.txt next to this script) has one repository per line:
#   NAME  GIT-URL  COMMIT  TOOLCHAIN  [NEXTEST ARGS...]
# TOOLCHAIN is `pin` for the repository's own rust-toolchain.toml, or a version such as 1.100.1. Lines starting with
# `#` are comments.
#
# For each: a shallow fetch of COMMIT and its submodules, `cargo nextest run --workspace --no-fail-fast --retries 0`
# once on LLVM and once under `brrrlift cargo --all-cranelift`, each in its own target directory, then every test whose result differs
# (or that one side lacks) is run 5 more times on each side. The backend is build CORPUS_BACKEND_BUILD (default 5) of the toolchain's
# release, `brrrlift install --tag rustc-<version>-<build>`; where there is none, `brrrlift build`.
# Results go to CORPUS_OUT (default ./corpus-out), one directory per repository, which appears only when the
# repository is finished: a stop half way leaves only CORPUS_OUT/.work, which the next run deletes and starts over.
# A finished repository is run again only if its commit, toolchain or backend changed, or with CORPUS_FORCE=1.
#
# Exit codes: 0 every repository finished (differences or not), 1 one could not be fetched, built or run (the rest
# still run), 64 usage, 66 a name that is not in the list, or no finished repository for `report`.
#
# Needs git, rustup, cargo-nextest, brrrlift, awk, grep. Linux and macOS (bash 3.2, BSD tools).
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
list=${CORPUS_LIST:-$here/corpus.txt}
out=${CORPUS_OUT:-$PWD/corpus-out}
build_no=${CORPUS_BACKEND_BUILD:-5}
reruns=${CORPUS_RERUNS:-5}
brrrlift=${BRRRLIFT:-brrrlift}

usage() { sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 64; }
say() { printf 'corpus: %s\n' "$*" >&2; }

entries() { grep -v -e '^[[:space:]]*#' -e '^[[:space:]]*$' "$list"; }

host() {
  local cpu
  if [ -r /proc/cpuinfo ]; then
    cpu=$(awk -F': ' '/^model name/ { print $2; exit }' /proc/cpuinfo)
  else
    cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null)
  fi
  printf '%s, %s CPUs, %s' "$(uname -sm)" "$(getconf _NPROCESSORS_ONLN)" "${cpu:-unknown CPU}"
}

# nextest's status lines (`--status-level all`), as `binary-id<TAB>test<TAB>status`. nextest right-aligns the status
# in 12 columns and adds the counter `(n/m)` or `(───)`; both are required, so a test's own output (indented further,
# as when a test runs nextest itself) can't be read as a result.
results() {
  awk '
    match($0, /^ *(PASS|FAIL|SKIP|TIMEOUT|LEAK|LEAK-FAIL|ABORT|SIG[A-Z0-9]+) \[[^]]*\] \([^)]*\) /) && index($0, " [") == 13 {
      line = substr($0, 1, RLENGTH); sub(/^ */, "", line); status = line; sub(/ .*/, "", status)
      rest = substr($0, RLENGTH + 1); bin = rest; sub(/ .*/, "", bin)
      print bin "\t" substr(rest, length(bin) + 2) "\t" status
    }' "$1"
}

# Runs nextest on one side, in that side's target directory; `clif` runs it under `brrrlift cargo --all-cranelift`. The log is $1,
# the rest are nextest's arguments.
nextest() {
  local side=$1 log=$2 sub=$3
  shift 3
  if [ "$side" = clif ]; then
    "$brrrlift" cargo --all-cranelift --tag "$tag" nextest "$sub" --target-dir "$work/target-$side" "$@" >"$log" 2>&1
  else
    cargo nextest "$sub" --target-dir "$work/target-$side" "$@" >"$log" 2>&1
  fi
}

# Every `llvm.<name> is not yet supported.` the backend compiled into a file, one per line.
unsupported() { grep -a -o -h -E 'llvm\.[A-Za-z0-9_.]+ is not yet supported\.' "$@" 2>/dev/null | sed 's/ is not yet supported\.$//' | sort -u; }

# One side: build, run every test once, keep the results. Leaves $work/$side.done when complete.
run_side() {
  local side=$1
  local dir=$work/$side
  [ -e "$work/$side.done" ] && return 0
  rm -rf "$dir" && mkdir -p "$dir"
  local target=$work/target-$side
  local t0 t1 t2 code
  t0=$(date +%s)
  (cd "$src" && nextest "$side" "$dir/build.log" run --no-run "${common[@]}")
  code=$?
  t1=$(date +%s)
  echo "$code" >"$dir/build.exit"
  echo $((t1 - t0)) >"$dir/build.seconds"
  if [ "$code" -ne 0 ]; then
    say "$name: the $side build failed (exit $code), $dir/build.log"
    : >"$dir/results.tsv"
    touch "$work/$side.done"
    return 1
  fi
  (cd "$src" && nextest "$side" "$dir/test.log" run "${common[@]}" "${run_flags[@]}")
  echo $? >"$dir/test.exit"
  t2=$(date +%s)
  echo $((t2 - t1)) >"$dir/test.seconds"
  results "$dir/test.log" >"$dir/results.tsv"
  # nextest's own count of the tests it started, against the results read: a line not read is not a pass.
  local started read
  started=$(sed -n 's/^ *Starting \([0-9][0-9]*\) tests\{0,1\} .*/\1/p' "$dir/test.log" | head -n 1)
  read=$(awk -F'\t' '$3 != "SKIP"' "$dir/results.tsv" | wc -l | tr -d ' ')
  if [ "${started:-x}" != "$read" ]; then
    say "$name: $side: nextest started ${started:-no} tests, $read results read from $dir/test.log"
    echo "${started:-none}" >"$dir/started.mismatch"
  fi
  du -sk "$target" | awk '{ print int($1 / 1024) }' >"$dir/target.mb"
  # What the tests don't reach: each test binary, and each crate's rlib, by what the backend put into it.
  if [ "$side" = clif ]; then
    # A list that failed or names no binary is not "0 unsupported names": the repository counts as not finished.
    if ! (cd "$src" && nextest clif "$dir/list.log" list "${common[@]}" --list-type binaries-only --message-format json) ||
      ! grep '^{' "$dir/list.log" | tr ',' '\n' | sed -n 's/.*"binary-path":"\(.*\)"/\1/p' >"$dir/binaries.txt" ||
      [ ! -s "$dir/binaries.txt" ]; then
      say "$name: could not list the test binaries, $dir/list.log"
      touch "$work/$side.done"
      return 1
    fi
    while read -r bin; do
      unsupported "$bin" | sed "s|^|$(basename "$bin")	|"
    done <"$dir/binaries.txt" | sort -u >"$dir/unsupported-binaries.tsv"
    find "$target" -name '*.rlib' | while read -r rlib; do
      unsupported "$rlib" | sed "s|^|$(basename "$rlib" .rlib | sed 's/^lib//; s/-[0-9a-f]*$//')	|"
    done | sort -u >"$dir/unsupported-crates.tsv"
  fi
  touch "$work/$side.done"
}

# Every test whose result differs between the sides, or that one side lacks: `binary-id<TAB>test<TAB>llvm<TAB>clif`.
compare() {
  awk -F'\t' '
    FNR == NR { llvm[$1 "\t" $2] = $3; next }
    { clif[$1 "\t" $2] = $3 }
    END {
      for (k in llvm) if (!(k in clif)) print k "\t" llvm[k] "\tmissing"
      for (k in clif) if (!(k in llvm)) print k "\tmissing\t" clif[k]
      for (k in llvm) if ((k in clif) && llvm[k] != clif[k]) print k "\t" llvm[k] "\t" clif[k]
    }' "$work/llvm/results.tsv" "$work/clif/results.tsv" | sort
}

# Runs each differing test $reruns more times on both sides: `side<TAB>run<TAB>binary-id<TAB>test<TAB>status`.
rerun() {
  local side run bins
  : >"$work/reruns.tsv"
  [ -s "$work/diffs.tsv" ] || return 0
  bins=$(cut -f1 "$work/diffs.tsv" | sort -u | sed 's/^/binary_id(=/; s/$/)/' | paste -s -d '|' - | sed 's/|/ | /g')
  local names=()
  while IFS= read -r n; do names+=("$n"); done < <(cut -f2 "$work/diffs.tsv" | sort -u)
  for side in llvm clif; do
    run=1
    while [ "$run" -le "$reruns" ]; do
      (cd "$src" && nextest "$side" "$work/rerun-$side-$run.log" run "${common[@]}" "${run_flags[@]}" \
        -E "$bins" -- --exact "${names[@]}")
      results "$work/rerun-$side-$run.log" | sed "s/^/$side	$run	/"
      run=$((run + 1))
    done
  done >"$work/reruns.tsv"
}

# Each differing test with how often it passed in the reruns, and a verdict.
verdicts() {
  awk -F'\t' -v n="$reruns" '
    FNR == NR { if ($5 == "PASS") pass[$1 "\t" $3 "\t" $4]++; seen[$1 "\t" $3 "\t" $4]++; next }
    {
      k = $1 "\t" $2; l = pass["llvm\t" k] + 0; c = pass["clif\t" k] + 0
      ls = seen["llvm\t" k] + 0; cs = seen["clif\t" k] + 0
      if (ls < n || cs < n) v = "not rerun on both sides (" ls " and " cs " of " n ")"
      else if (l > 0 && l < n) v = "flaky on LLVM too"
      else if (l == c) v = "the same in the reruns"
      else if (c > 0 && c < n) v = "intermittent on Cranelift"
      else v = "differs every time"
      print $0 "\t" l "/" n "\t" c "/" n "\t" v
    }' "$work/reruns.tsv" "$work/diffs.tsv"
}

# A side's results in a few words: `12 tests: 10 passed, 1 failed, 1 killed by a signal`, leaving out what is 0.
tally() {
  awk -F'\t' '
    { n++ }
    $3 == "PASS" { p++ } $3 == "FAIL" { f++ } $3 == "SKIP" { s++ } $3 == "TIMEOUT" { t++ } $3 ~ /^SIG/ { g++ }
    $3 !~ /^(PASS|FAIL|SKIP|TIMEOUT|SIG)/ { o++ }
    function part(c, what) { if (c) printf ", %d %s", c, what }
    END {
      printf "%d tests:", n; out = sprintf("%d passed", p + 0)
      printf " %s", out; part(f, "failed"); part(s, "skipped"); part(t, "timed out"); part(g, "killed by a signal"); part(o, "other")
      print ""
    }' "$1"
}

# The verdicts in a few words: `2: 1 differs every time, 1 flaky on LLVM too`.
verdict_tally() {
  printf '%s' "$(wc -l <"$1" | tr -d ' ')"
  cut -f7 "$1" | sort | uniq -c | awk '{ n = $1; sub(/^ *[0-9]+ /, ""); printf "%s%s %s", (NR > 1 ? ", " : ": "), n, $0 }'
}

# A repository that could not be run: its reason, kept apart from the results, for `report`.
fail() {
  say "$name: $1"
  rm -rf "$out/.failed/$name" && mkdir -p "$out/.failed/$name"
  printf '%s\n' "$1" >"$out/.failed/$name/reason"
  rm -rf "$work"
}

# One repository from the list. Returns 1 if it could not be fetched, built or run.
one() {
  name=$1 url=$2 commit=$3 toolchain=$4
  shift 4
  run_args=("$@")
  local final=$out/$name
  work=$out/.work/$name
  src=$work/src

  if [ "$toolchain" = pin ]; then unset RUSTUP_TOOLCHAIN; else export RUSTUP_TOOLCHAIN=$toolchain; fi
  # The key, without the backend: which toolchain a `pin` names is known only after the fetch.
  if [ -z "${CORPUS_FORCE:-}" ] && [ -f "$final/key" ] && grep -qx "$url $commit $toolchain $build_no $*" "$final/key"; then
    say "$name: finished already ($final)"
    return 0
  fi
  say "$name: $url at $commit"
  rm -rf "$work" && mkdir -p "$src"
  if ! (cd "$src" && git init -q && git fetch -q --depth 1 "$url" "$commit" && git -c advice.detachedHead=false checkout -q FETCH_HEAD); then
    fail "could not fetch $commit from $url"
    return 1
  fi
  # A workspace member may be a submodule (glam's tools/codegen).
  if [ -f "$src/.gitmodules" ] && ! (cd "$src" && git submodule -q update --init --recursive --depth 1); then
    fail "could not fetch the submodules of $commit"
    return 1
  fi

  local vv version hash
  vv=$(cd "$src" && rustc -vV) || { fail "no rustc for this repository's toolchain"; return 1; }
  version=$(printf '%s\n' "$vv" | sed -n 's/^release: //p')
  hash=$(printf '%s\n' "$vv" | sed -n 's/^commit-hash: //p')
  tag=rustc-$version-$build_no
  if ! (cd "$src" && "$brrrlift" install --tag "$tag" >/dev/null); then
    say "$name: no published backend $tag, building one"
    (cd "$src" && "$brrrlift" build >/dev/null) || { fail "brrrlift build failed"; return 1; }
    tag=$(cd "$src" && "$brrrlift" path | awk -F/ '{ print $(NF - 1) }')
  fi

  # The list's arguments select what to build as well as what to run; without `-p`, the whole workspace.
  common=(--color never)
  case " $* " in *" -p "* | *" --package "*) ;; *) common+=(--workspace) ;; esac
  common+=(${run_args[@]+"${run_args[@]}"})
  run_flags=(--no-fail-fast --retries 0 --no-tests=pass --show-progress counter --status-level all --final-status-level none)
  if [ -f "$src/Cargo.lock" ]; then
    common+=(--locked)
  else
    # No lock file in the repository: resolve once, so both sides build the same versions.
    (cd "$src" && cargo generate-lockfile -q) || { fail "cargo generate-lockfile failed"; return 1; }
    cp "$src/Cargo.lock" "$work/Cargo.lock.generated"
    common+=(--locked)
  fi

  # The target directory goes to cargo as a flag, not in the environment, where a test that runs cargo itself would
  # find it and build into the same directory. Such a test builds into its own `./target`, as it would where no
  # target directory is configured; under `brrrlift cargo --all-cranelift`, brrrlift's own relative `target/brrrlift`.
  export CARGO_TARGET_DIR=target CARGO_INCREMENTAL=0
  unset RUSTC_WRAPPER CARGO_BUILD_BUILD_DIR
  local failed=0
  run_side llvm || failed=1
  run_side clif || failed=1
  if [ "$failed" -eq 0 ]; then
    compare >"$work/diffs.tsv"
    rerun
    verdicts >"$work/verdicts.tsv"
  fi
  rm -rf "$work/target-llvm" "$work/target-clif" "$src"

  local ll cl
  {
    printf 'name\t%s\nurl\t%s\ncommit\t%s\n' "$name" "$url" "$commit"
    printf 'toolchain\t%s (%s)\nbackend\t%s\nhost\t%s\ndate\t%s\n' "$version" "$hash" "$tag" "$(host)" "$(date -u +%Y-%m-%d)"
    printf 'nextest args\t%s\n' "$*"
    for side in llvm clif; do
      if [ "$(cat "$work/$side/build.exit")" -ne 0 ]; then
        printf '%s\tbuild failed (exit %s)\n' "$side" "$(cat "$work/$side/build.exit")"
        continue
      fi
      printf '%s\t%s; build %s s, tests %s s, target %s MB, nextest exit %s\n' "$side" "$(tally "$work/$side/results.tsv")" \
        "$(cat "$work/$side/build.seconds")" "$(cat "$work/$side/test.seconds")" "$(cat "$work/$side/target.mb")" \
        "$(cat "$work/$side/test.exit")"
    done
  } >"$work/summary.txt"
  ls "$work"/*/started.mismatch >/dev/null 2>&1 && failed=1
  if [ "$failed" -ne 0 ]; then
    rm -rf "$out/.failed/$name" && mkdir -p "$out/.failed" && mv "$work" "$out/.failed/$name"
    say "$name: not finished; its logs are in $out/.failed/$name"
    return 1
  fi
  ll=$(wc -l <"$work/verdicts.tsv" | tr -d ' ')
  cl=$(cut -f2 "$work/clif/unsupported-binaries.tsv" | sort -u | wc -l | tr -d ' ')
  printf 'differences\t%s\nunsupported in test binaries\t%s\n' "$(verdict_tally "$work/verdicts.tsv")" "$cl" >>"$work/summary.txt"
  echo "$url $commit $toolchain $build_no $*" >"$work/key"
  rm -rf "$final" "$out/.failed/$name" && mv "$work" "$final"
  say "$name: done, $ll differing, $cl unsupported names in the test binaries ($final)"
}

field() { awk -F'\t' -v k="$2" '$1 == k { print $2 }' "$1"; }

report() {
  local found=0 s d
  echo '| Repository | Commit | Toolchain, backend | Date, host | LLVM | Cranelift | Differing, after 5 reruns each | Unsupported names in test binaries |'
  echo '| --- | --- | --- | --- | --- | --- | --- | --- |'
  for s in "$out"/*/summary.txt; do
    [ -f "$s" ] || continue
    found=1
    d=$(dirname "$s")
    printf '| %s | `%s` | %s, `%s` | %s, %s | %s | %s | %s | %s |\n' "$(field "$s" name)" "$(field "$s" commit | cut -c1-12)" \
      "$(field "$s" toolchain | cut -d' ' -f1)" "$(field "$s" backend)" "$(field "$s" date)" "$(field "$s" host | cut -d, -f1-2)" \
      "$(tally "$d/llvm/results.tsv")" \
      "$(tally "$d/clif/results.tsv")" "$(verdict_tally "$d/verdicts.tsv")" \
      "$(cut -f2 "$d/clif/unsupported-binaries.tsv" | sort -u | wc -l | tr -d ' ')"
  done
  [ "$found" -eq 1 ] || { say "no finished repository in $out"; exit 66; }
  for s in "$out"/.failed/*; do
    [ -d "$s" ] || continue
    [ -f "$out/$(basename "$s")/summary.txt" ] && continue
    if [ -f "$s/reason" ]; then
      printf -- '- %s: not finished, %s\n' "$(basename "$s")" "$(cat "$s/reason")"
    else
      printf -- '- %s: not finished, %s\n' "$(basename "$s")" "$(awk -F'\t' '$1 == "llvm" || $1 == "clif" { printf "%s %s; ", $1, $2 }' "$s/summary.txt")"
    fi
  done
}

intrinsics() {
  local found=0 d
  for d in "$out"/*/clif; do
    [ -f "$d/unsupported-crates.tsv" ] || continue
    found=1
    awk -F'\t' -v r="$(basename "$(dirname "$d")")" '{ print r "\t" $1 "\t" $2 }' "$d/unsupported-crates.tsv"
  done
  [ "$found" -eq 1 ] || { say "no finished repository in $out"; exit 66; }
}

[ $# -ge 1 ] || usage
cmd=$1
shift
case $cmd in
  report) report; exit 0 ;;
  intrinsics) intrinsics; exit 0 ;;
  run) ;;
  *) usage ;;
esac
[ -f "$list" ] || { say "no list at $list"; exit 66; }
wanted=" $* "
for want in "$@"; do
  entries | awk -v n="$want" '$1 == n { f = 1 } END { exit !f }' || { say "$want is not in $list"; exit 66; }
done
mkdir -p "$out/.work"
status=0
# The list is read whole first: the commands below read stdin.
lines=()
while IFS= read -r l; do lines+=("$l"); done < <(entries)
[ "${#lines[@]}" -gt 0 ] || { say "no repository in $list"; exit 66; }
for l in "${lines[@]}"; do
  # shellcheck disable=SC2086 # the line's fields are its words
  set -- $l
  [ $# -ge 4 ] || { say "a line needs NAME GIT-URL COMMIT TOOLCHAIN: $l"; exit 64; }
  [ "$wanted" = "  " ] || case $wanted in *" $1 "*) ;; *) continue ;; esac
  one "$@" </dev/null || status=1
done
exit "$status"
