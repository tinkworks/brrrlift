#!/usr/bin/env bash
# Builds same-code.rs with the Cranelift backend, with full debug info and with `debug = 1`, for which patch 0008 does
# nothing, and fails unless each function has the same instructions in both: showing variables may not make Cranelift
# choose others. Without optimizations and with them. Registers and moves aren't compared: patch 0008 gives an `i128` or
# `u128` more names in Cranelift's IR, and the register allocator's choices depend on how many there are. Nor is, on
# x86_64, a product with a constant: there Cranelift reads the constant from memory if both operands are an `iconcat`,
# as those that patch 0008 adds are.
#
#   same-code.sh <toolchain> <backend> <empty work directory> [target]
#
# Another target than the host's needs its standard library (`rustup target add`) and llvm-objdump.
set -euo pipefail

[[ $# -eq 3 || $# -eq 4 ]] || { echo "usage: $0 <toolchain> <backend> <work directory> [target]" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
target=${4:-$(rustup run "$toolchain" rustc -vV | sed -n 's/^host: //p')}
here=$(cd "$(dirname "$0")" && pwd)

objdump=objdump
if [[ $# -eq 4 ]]; then objdump=llvm-objdump; fi
command -v "$objdump" >/dev/null || { echo "::error::$objdump is not installed"; exit 1; }

mkdir -p "$work"
cp "$here/same-code.rs" "$work/"
cd "$work"

code() { # <directory> <flags...>: the instructions of each function, without operands and moves, are in <directory>.txt
  local dir=$1
  shift
  mkdir "$dir"
  # Without the threshold rustc leaves the code of small functions to the crates that call them.
  RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 --crate-type lib --emit obj --target "$target" \
    -C codegen-units=1 -C overflow-checks=off -Zcross-crate-inline-threshold=never -Zcodegen-backend="$backend" "$@" same-code.rs -o "$dir/code.o"
  "$objdump" -d --no-show-raw-insn "$dir/code.o" >"$dir.disassembly"
  # `nop` and `udf` fill the space between functions.
  awk -v x86="$([[ $target != x86_64-* ]] || echo 1)" '
    /^[0-9a-f]+ <.*>:$/ { skip = x86 && /constant3mul/; if (!skip) print $2; next }
    !skip && /^ *[0-9a-f]+:/ && $2 !~ /^(mov|nop|udf)/ { print "  " $2 }
  ' "$dir.disassembly" >"$dir.txt"
}

fail=0
for level in 0 3; do
  code "limited-$level" -C opt-level="$level" -C debuginfo=1
  code "full-$level" -C opt-level="$level" -C debuginfo=2
  functions=$(grep -c '^<.*>:$' "full-$level.txt" || true)
  if [[ $functions -lt 600 ]]; then
    echo "::error::only $functions functions in the disassembly at opt-level $level"
    fail=1
  elif ! diff -U 12 "limited-$level.txt" "full-$level.txt" >"$level.diff"; then
    head -60 "$level.diff"
    echo "::error::full debug info changes the instructions for $target at opt-level $level (- without, + with it)"
    fail=1
  else
    echo "opt-level $level: $functions functions for $target have the same instructions with full debug info"
  fi
done
exit "$fail"
