#!/usr/bin/env bash
# Builds backtrace.rs and its dependency backtrace-dep.rs with LLVM and with the Cranelift backend, at
# `-C debuginfo=2` and at `line-tables-only`, runs each with RUST_BACKTRACE=1, and keeps the frames in those two files
# as `function file:line:column`. Fails unless, at each level, the backend's frames are LLVM's, every frame's line
# ends in `// frame`, and every `// frame` line is in a frame. A call's line and column are patches/0003's: without it
# the backend names the line and column a call expression starts on, LLVM the call's own (the method's name). Names
# are compared at full debuginfo only: with line tables only, LLVM's DWARF has short names, and what a backtrace shows
# for them depends on the platform (`main` without its crate on Linux, `generic_area<u32>` on macOS), so that level
# compares each frame's file, line and column, in order.
#
# On macOS it builds with `-C split-debuginfo=unpacked`, what cargo's dev profile uses there, and the backend's
# backtraces are wrong (tinkworks/brrrlift#39): frames name the wrong functions and lines, or none of these files. There
# it checks LLVM's frames, and that the backend's still differ from them, so that it fails, and the README gets
# updated, once they match.
#
#   backtrace.sh <toolchain> <backend.so> <empty work directory>
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <toolchain> <backend> <work directory>" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
here=$(cd "$(dirname "$0")" && pwd)
split=()
macos=false
if [[ $(uname -s) == Darwin ]]; then
  split=(-C split-debuginfo=unpacked)
  macos=true
fi

mkdir -p "$work"
cp "$here/backtrace.rs" "$here/backtrace-dep.rs" "$work/"
cd "$work"

# Every `// frame` line, as `file:line`.
grep -n '// frame$' backtrace.rs backtrace-dep.rs | cut -d: -f1,2 | sort -u >want.txt
test -s want.txt

# Each `N: function` line followed by `at ./file:line:col`, kept when the file is one of the two.
frames() { # <level>
  awk -v level="$1" '
    /^ *[0-9]+: / { sub(/^ *[0-9]+: /, ""); fn = $0; next }
    /^ *at / {
      sub(/^ *at /, "")
      if ($0 ~ /^(\.\/)?backtrace(-dep)?\.rs:[0-9]+:[0-9]+$/) {
        sub(/^\.\//, "")
        if (level == "line-tables-only") fn = "-"
        print fn " " $0
      }
      next
    }
    /^== / { print }
    /panicked at / { sub(/^.*panicked at /, "panicked at "); print }
  '
}

build() { # <name> <debuginfo> [rustc flags...]
  local name=$1 level=$2
  shift 2
  rustup run "$toolchain" rustc --edition 2021 -C debuginfo="$level" ${split[@]+"${split[@]}"} "$@" --crate-type lib --crate-name dep \
    backtrace-dep.rs -o "libdep-$name.rlib"
  rustup run "$toolchain" rustc --edition 2021 -C debuginfo="$level" ${split[@]+"${split[@]}"} "$@" --extern dep="libdep-$name.rlib" \
    backtrace.rs -o "$name"
  # The program ends in a panic: exit 101 and nothing else.
  local code=0
  RUST_BACKTRACE=1 "./$name" >"$name.out" 2>&1 || code=$?
  [[ $code -eq 101 ]] || { cat "$name.out"; echo "::error::$name exited $code, not 101 (a panic)"; return 1; }
  frames "$level" <"$name.out" >"$name.txt"
  # No frame in these files at all: show what the backtrace said instead.
  grep -Eqv '^==|^panicked at' "$name.txt" || { echo "$name printed:"; head -40 "$name.out"; }
}

fail=0
for level in 2 line-tables-only; do
  build "llvm-$level" "$level"
  RUSTC_BOOTSTRAP=1 build "clif-$level" "$level" -Zcodegen-backend="$backend"
  for name in "llvm-$level" "clif-$level"; do
    awk '!/^==/ && !/^panicked at/ { n = split($NF, p, ":"); print p[1] ":" p[2] }' "$name.txt" | sort -u >"$name.got"
    if [[ $name == clif-* ]] && $macos; then
      cat "$name.txt"
      if cmp -s "llvm-$level.txt" "$name.txt"; then
        echo "::error::$name: the backend's backtrace is LLVM's on macOS now: update the README's Limits and this check"
        fail=1
      else
        echo "::warning::debuginfo=$level: on macOS the backend's backtrace (above) is not LLVM's (#39), as the README says"
      fi
    elif ! diff -u want.txt "$name.got" >"$name.diff"; then
      echo "::error::$name: its frames' lines (+) are not the \`// frame\` lines (-)"
      cat "$name.diff"
      fail=1
    fi
  done
  if $macos; then
    continue
  elif diff -u "llvm-$level.txt" "clif-$level.txt"; then
    echo "debuginfo=$level: $(grep -Evc '^==|^panicked at' "clif-$level.txt") frames, the same on both"
  else
    echo "::error::debuginfo=$level: the backend's frames (+) differ from LLVM's (-)"
    fail=1
  fi
done
exit "$fail"
