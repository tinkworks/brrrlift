#!/usr/bin/env bash
# Builds debugger.rs with `-g`, with LLVM and with the Cranelift backend, and drives gdb through each: a breakpoint on
# the `// break` line, `bt 2`, `next`, `step` into a closure, `finish`, `next` back into `main`, and the line gdb stops
# on after each. Fails unless that transcript, addresses and argument lists taken out, is the same on both. Arguments and
# local variables are locals.sh's.
#
#   debugger.sh <toolchain> <backend.so> <empty work directory>
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <toolchain> <backend> <work directory>" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
here=$(cd "$(dirname "$0")" && pwd)
command -v gdb >/dev/null || { echo "::error::gdb is not installed"; exit 1; }

mkdir -p "$work"
cp "$here/debugger.rs" "$work/"
cd "$work"
line=$(grep -n '// break$' debugger.rs | cut -d: -f1)
[[ $line =~ ^[0-9]+$ ]] || { echo "::error::debugger.rs needs exactly one \`// break\` line"; exit 1; }

rustup run "$toolchain" rustc -g debugger.rs -o llvm
RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc -g -Zcodegen-backend="$backend" debugger.rs -o clif

session() { # <binary>
  rustup run "$toolchain" rust-gdb -q -nx -batch \
    -ex 'set pagination off' -ex 'set print frame-arguments none' -ex 'set debuginfod enabled off' \
    -ex "break debugger.rs:$line" -ex run \
    -ex 'bt 2' -ex next -ex 'info line *$pc' -ex step -ex 'bt 1' -ex finish -ex next -ex next -ex 'info line *$pc' \
    -ex kill "./$1" 2>&1 |
    grep -v '^\[\|^Using host libthread_db' |
    sed -E -e 's/0x[0-9a-f]+ in //; s/ at 0x[0-9a-f]+:/:/; s/ \([^()]*\) at / at /' \
      -e 's/^(Line [0-9]+ of "[^"]*").*/\1/; s/^(#[0-9]+) +/\1 /'
}

fail=0
for b in llvm clif; do session "$b" >"$b.gdb"; done
cat llvm.gdb
if grep -q "^Breakpoint 1, .* at debugger.rs:$line$" llvm.gdb && diff -u llvm.gdb clif.gdb; then
  echo "gdb: the breakpoint, the stack and each step stop at the same function and line on both"
else
  echo "::error::gdb on the backend (+) stops elsewhere than on LLVM (-)"
  fail=1
fi
exit "$fail"
