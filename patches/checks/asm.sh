#!/usr/bin/env bash
# Builds asm.rs with LLVM and with the Cranelift backend, at opt-level 0 and 3, and runs each: every case asserts its
# own value, and the backend's output must be LLVM's, line for line; in one codegen unit too, where every function is
# private to its unit. LLVM also builds and runs the two cases behind a cfg, so they are right; on the backend each must
# fail with its own error, so that this check fails, and the README's "Limits" gets updated, the day one builds.
#
#   asm.sh <toolchain> <backend.so> <empty work directory>
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <toolchain> <backend> <work directory>" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
here=$(cd "$(dirname "$0")" && pwd)

mkdir -p "$work"
cp "$here/asm.rs" "$work/"
cd "$work"

rustc() { rustup run "$toolchain" rustc --edition 2021 "$@"; }
clif() { RUSTC_BOOTSTRAP=1 rustc -Zcodegen-backend="$backend" "$@"; }

for opt in 0 3; do
  rustc -C opt-level=$opt asm.rs -o "llvm-$opt"
  clif -C opt-level=$opt asm.rs -o "clif-$opt"
  clif -C opt-level=$opt -C codegen-units=1 asm.rs -o "clif-$opt-1"
  "./llvm-$opt" >"llvm-$opt.txt"
  "./clif-$opt" >"clif-$opt.txt"
  "./clif-$opt-1" >"clif-$opt-1.txt"
  test "$(wc -l <"llvm-$opt.txt")" -ge 16
  diff -u "llvm-$opt.txt" "clif-$opt.txt"
  diff -u "llvm-$opt.txt" "clif-$opt-1.txt"
  echo "opt-level=$opt: $(wc -l <"clif-$opt.txt" | tr -d ' ') cases, the same on both"
  rustc -C opt-level=$opt --cfg asm_global_sym --cfg asm_label asm.rs -o "llvm-all-$opt"
  "./llvm-all-$opt" | grep -E '^(global-sym|label-)' | tee "llvm-all-$opt.txt"
  test "$(wc -l <"llvm-all-$opt.txt")" -eq 3
done

# `label` is a compile error naming what is missing; a `sym` in `global_asm!` compiles, and the linker doesn't find the
# function (each linker says it its own way).
fail=0
refused() { # <cfg> <the error it gives, a regular expression>
  if clif --cfg "$1" asm.rs -o "clif-$1" >"clif-$1.err" 2>&1; then
    echo "::error::the backend now builds --cfg $1: run it here and update the README's Limits"
    fail=1
  elif grep -qiE "$2" "clif-$1.err"; then
    echo "--cfg $1: refused, as the README says: $2"
  else
    cat "clif-$1.err"
    echo "::error::the backend refuses --cfg $1 with another error than \"$2\""
    fail=1
  fi
}
refused asm_global_sym "undefined (symbol|reference)"
refused asm_label "cranelift doesn't support labels in inline assembly"
exit "$fail"
