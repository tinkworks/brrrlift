#!/usr/bin/env bash
# Does a program built with a backend catch panics as LLVM's does? Builds patches/checks/panics (a program and a crate
# it uses) with LLVM, then with each of the two crates on the backend and on LLVM, in one and in 16 codegen units,
# unoptimized and optimized, and compares what each prints. Then `panic = "abort"`, which must still abort.
#
# Also a `no_std` crate with `panic = "abort"`, unoptimized and optimized: as a program, as a staticlib in a C program
# and as a library in a std program. Each must build, run as LLVM's does, and name `rust_eh_personality`, which such a
# program needn't have, only where LLVM's object does. For macOS and Linux.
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

# same <name> <the program LLVM built> <the backend's>: both print the same lines and exit with the same code.
same() {
  local name=$1 llvm=0 clif=0
  "$2" >"$2.txt" 2>&1 || llvm=$?
  "$3" >"$3.txt" 2>&1 || clif=$?
  if [[ -s "$2.txt" && "$llvm" == "$clif" ]] && cmp -s "$2.txt" "$3.txt"; then
    echo "ok $name"
  else
    echo "FAILED $name: exit $clif, LLVM's $llvm; what it printed, against LLVM's:"
    diff "$2.txt" "$3.txt" | head -10 || true
    failed=1
  fi
}

# builds <name> <command...>: runs the command, and reports a failure of it.
builds() {
  local name=$1
  shift
  if ! "$@" >"$name.err" 2>&1; then
    echo "FAILED $name: it doesn't build:"
    grep -E 'error|panicked|IncompatibleSignature|"_|undefined' "$name.err" | cut -c1-300 | head -8 || true
    failed=1
    return 1
  fi
}

# shellcheck disable=SC2329 # `builds` runs it.
no_std() { # <llvm|clif> <rustc arguments...>
  local with=$1
  shift
  compile "$with" -Cpanic=abort "$@" "$source/no-std.rs"
}

# shellcheck disable=SC2329 # `builds` runs it.
staticlib() { # <llvm|clif> <name> <rustc arguments...>
  local with=$1 name=$2
  shift 2
  no_std "$with" --crate-type staticlib --cfg staticlib "$@" -o "$name.a" && cc "$source/no-std.c" "$name.a" foreign.o -o "$name"
}

# shellcheck disable=SC2329 # `builds` runs it.
user() { # <llvm|clif> <name> <rustc arguments...>
  local with=$1 name=$2
  shift 2
  mkdir "$name-lib"
  compile "$with" --crate-type rlib --crate-name no_std --cfg core_code "$@" "$source/no-std.rs" \
    -o "$name-lib/libno_std.rlib" &&
    compile "$with" "$@" --extern "no_std=$name-lib/libno_std.rlib" -Clink-arg=foreign.o \
      "$source/no-std-user.rs" -o "$name"
}

# Whether an object names the personality function: `yes` or `no`.
names_personality() {
  local symbols
  symbols=$(nm -u "$1")
  if grep -q rust_eh_personality <<<"$symbols"; then echo yes; else echo no; fi
}

# What a `no_std` program links itself: C's library and, for foreign.c, the unwinder.
if [[ $(uname -s) == Darwin ]]; then
  system=(-lSystem)
else
  system=(-Clink-arg=-lc -Clink-arg=-lgcc_s)
fi

cc -c "$source/foreign.c" -o foreign.o
for opt in 0 3; do
  for cfgs in "" "stub" "stub core_code"; do
    name="no_std${cfgs:+-${cfgs/ /-}}-O$opt"
    flags=("-Copt-level=$opt")
    for cfg in $cfgs; do flags+=(--cfg "$cfg"); done
    for with in llvm clif; do
      builds "$name-$with" no_std "$with" --cfg program -Clink-arg=foreign.o "${system[@]}" "${flags[@]}" -o "$name-$with" || continue 2
      builds "$name-staticlib-$with" staticlib "$with" "$name-staticlib-$with" "${flags[@]}" || continue 2
    done
    same "$name" "./$name-llvm" "./$name-clif"
    same "$name-staticlib" "./$name-staticlib-llvm" "./$name-staticlib-clif"
  done

  for panic in abort unwind; do
    name="no_std-library-$panic-O$opt"
    for with in llvm clif; do
      builds "$name-$with" user "$with" "$name-$with" "-Copt-level=$opt" "-Cpanic=$panic" || continue 2
    done
    same "$name" "./$name-llvm" "./$name-clif"
  done

  # Core's code has something to drop but nothing that can unwind; a call to a "C-unwind" function can.
  name="no_std-objects-O$opt"
  named=
  for with in llvm clif; do
    builds "$name-$with" no_std "$with" --cfg program --cfg core_code "-Copt-level=$opt" -Ccodegen-units=1 \
      --emit=obj -o "$name-$with.o" || continue 2
    builds "$name-user-$with" compile "$with" "-Copt-level=$opt" -Cpanic=abort -Ccodegen-units=1 \
      --extern "no_std=no_std-library-abort-O$opt-llvm-lib/libno_std.rlib" --emit=obj "$source/no-std-user.rs" \
      -o "$name-user-$with.o" || continue 2
    named+="$with $(names_personality "$name-$with.o") $(names_personality "$name-user-$with.o") "
  done
  if [[ "$named" == "llvm no yes clif no yes " ]]; then
    echo "ok $name"
  else
    echo "FAILED $name: which objects name the personality function, expected 'no yes' for both: $named"
    failed=1
  fi
done
exit "$failed"
