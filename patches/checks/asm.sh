#!/usr/bin/env bash
# Builds asm.rs with LLVM and with the Cranelift backend, at opt-level 0 and 3, and runs each: every case asserts its
# own value, and the backend's output must be LLVM's, line for line. LLVM also builds and runs the two cases behind a
# cfg, so they are right; the backend must refuse each with its own error, so that this check fails, and the README's
# "Limits" gets updated, the day it compiles one.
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
  "./llvm-$opt" >"llvm-$opt.txt"
  "./clif-$opt" >"clif-$opt.txt"
  test "$(wc -l <"llvm-$opt.txt")" -ge 11
  diff -u "llvm-$opt.txt" "clif-$opt.txt"
  echo "opt-level=$opt: $(wc -l <"clif-$opt.txt" | tr -d ' ') cases, the same on both"
  rustc -C opt-level=$opt --cfg asm_sym --cfg asm_label asm.rs -o "llvm-all-$opt"
  "./llvm-all-$opt" | grep -E '^(sym|label)-' | tee "llvm-all-$opt.txt"
  test "$(wc -l <"llvm-all-$opt.txt")" -eq 5
done

# Each refusal is a compile error naming what is missing.
fail=0
refused() { # <cfg> <the error the backend gives>
  if clif --cfg "$1" asm.rs -o "clif-$1" >"clif-$1.err" 2>&1; then
    echo "::error::the backend now compiles --cfg $1: run it here and update the README's Limits"
    fail=1
  elif grep -qF "$2" "clif-$1.err"; then
    echo "--cfg $1: refused, as the README says: $2"
  else
    cat "clif-$1.err"
    echo "::error::the backend refuses --cfg $1 with another error than \"$2\""
    fail=1
  fi
}
refused asm_sym "asm! and global_asm! sym operands are not yet supported"
refused asm_label "cranelift doesn't support labels in inline assembly"
exit "$fail"
