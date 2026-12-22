#!/usr/bin/env bash
# Does a program built with a backend catch panics as LLVM's does? Builds patches/checks/panics (a program and a crate
# it uses) with LLVM, then with each of the two crates on the backend and on LLVM, in one and in 16 codegen units,
# unoptimized and optimized, and compares what each prints. Then `panic = "abort"`, which must still abort.
#
#   scripts/check-panics.sh <toolchain> <backend file> <new directory to work in>
set -euo pipefail

toolchain=${1:?usage: check-panics.sh <toolchain> <backend> <directory>}
backend=${2:?usage: check-panics.sh <toolchain> <backend> <directory>}
work=${3:?usage: check-panics.sh <toolchain> <backend> <directory>}
source=$(cd "$(dirname "$0")/../patches/checks/panics" && pwd)
[[ -f "$backend" ]] || { echo "no backend at $backend" >&2; exit 1; }
backend=$(cd "$(dirname "$backend")" && pwd)/$(basename "$backend")
mkdir "$work" # Fails if it is there: what an earlier run left must not pass for this one's.
cd "$work"

# compile <llvm|clif> <rustc arguments...>
compile() {
  local with=$1
  shift
  if [[ "$with" == clif ]]; then set -- "-Zcodegen-backend=$backend" "$@"; fi
  RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 "$@"
}

# program <directory> <the crate's compiler> <the program's compiler> <rustc arguments...>
program() {
  local dir=$1 dep=$2 main=$3
  shift 3
  mkdir "$dir"
  compile "$dep" --crate-type rlib --crate-name dep "$@" "$source/dep.rs" -o "$dir/libdep.rlib"
  compile "$main" --crate-name main "$@" --extern "dep=$dir/libdep.rlib" "$source/main.rs" -o "$dir/main"
}

program expected llvm llvm
expected/main >expected.txt
test "$(wc -l <expected.txt)" -ge 30

failed=0
for crates in "clif clif" "llvm clif" "clif llvm"; do
  for units in 1 16; do
    for opt in 0 3; do
      name="${crates/ /-}-cgu$units-O$opt"
      # shellcheck disable=SC2086 # Two words: the compiler of each crate.
      program "$name" $crates "-Ccodegen-units=$units" "-Copt-level=$opt"
      status=0
      "$name/main" >"$name.txt" 2>"$name.err" || status=$?
      if [[ "$status" == 0 ]] && cmp -s expected.txt "$name.txt"; then
        echo "ok $name"
      else
        echo "FAILED $name: exit $status; what it printed, against LLVM's:"
        diff expected.txt "$name.txt" | head -10 || true
        tail -5 "$name.err"
        failed=1
      fi
    done
  done
done

# Nothing is caught and nothing is dropped: the program aborts (134 is SIGABRT).
program abort clif clif -Cpanic=abort
status=0
{ abort/main uncaught >abort.txt 2>&1; } 2>/dev/null || status=$?
if [[ "$status" == 134 && ! -s abort.txt ]]; then
  echo "ok panic=abort"
else
  echo "FAILED panic=abort: exit $status, expected 134"
  cat abort.txt
  failed=1
fi
exit "$failed"
