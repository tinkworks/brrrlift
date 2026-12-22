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
# On macOS (patches/0005) it does so for each form of `-C split-debuginfo`, in one and in 16 codegen units, and with
# either crate built by LLVM:
#   unpacked  the debuginfo stays in the object files, what cargo's dev profile uses there
#   packed    dsymutil collects it in a .dSYM, rustc's own default there
#   off       it goes with the object files: LLVM's backtraces have names and no lines, and the backend's must have the
#             same names
# There it also builds both crates optimized. LLVM merges other frames than the backend then, so each of the backend's
# lines only has to end in `// frame`.
#
#   backtrace.sh <toolchain> <backend.so> <empty work directory>
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <toolchain> <backend> <work directory>" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
here=$(cd "$(dirname "$0")" && pwd)
# `-` is rustc's default. A variant is the dependency's compiler, the program's, and the codegen units.
splits=(-)
variants=("clif clif -")
macos=false
if [[ $(uname -s) == Darwin ]]; then
  splits=(unpacked packed off)
  variants=("clif clif 1" "clif clif 16" "llvm clif 16" "clif llvm 16")
  macos=true
fi

mkdir -p "$work"
cp "$here/backtrace.rs" "$here/backtrace-dep.rs" "$work/"
cd "$work"

# Every `// frame` line, as `file:line`.
grep -n '// frame$' backtrace.rs backtrace-dep.rs | cut -d: -f1,2 | sort -u >want.txt
test -s want.txt

# Each `N: function` line followed by `at ./file:line:col`, kept when the file is one of the two. With `off` there are
# no files, so each function of the two crates.
frames() { # <level> <split>
  awk -v level="$1" -v split_debuginfo="$2" '
    /^ *[0-9]+: / {
      sub(/^ *[0-9]+: /, ""); fn = $0
      if (split_debuginfo == "off" && fn ~ /^<*(backtrace|dep)::/) print fn " -"
      next
    }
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

compile() { # <llvm|clif> <rustc arguments...>
  local with=$1
  shift
  if [[ $with == clif ]]; then
    RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 -Zcodegen-backend="$backend" "$@"
  else
    rustup run "$toolchain" rustc --edition 2021 "$@"
  fi
}

build() { # <name> <the dependency's compiler> <the program's> <debuginfo> <split> [rustc flags...]
  local name=$1 dep=$2 main=$3 level=$4 split=$5
  shift 5
  set -- -C debuginfo="$level" "$@"
  if [[ $split != - ]]; then set -- -C split-debuginfo="$split" "$@"; fi
  compile "$dep" "$@" --crate-type lib --crate-name dep backtrace-dep.rs -o "libdep-$name.rlib"
  # Its own directory: a backtrace looks through every .dSYM beside the program.
  mkdir -p "$name"
  compile "$main" "$@" --extern dep="libdep-$name.rlib" backtrace.rs -o "$name/main"
  # The program ends in a panic: exit 101 and nothing else.
  local code=0
  RUST_BACKTRACE=1 "$name/main" >"$name.out" 2>&1 || code=$?
  [[ $code -eq 101 ]] || { cat "$name.out"; echo "::error::$name exited $code, not 101 (a panic)"; return 1; }
  frames "$level" "$split" <"$name.out" >"$name.txt"
  # No frame in these files at all: show what the backtrace said instead.
  grep -Eqv '^==|^panicked at' "$name.txt" || { echo "$name printed:"; head -40 "$name.out"; }
  awk '!/^==/ && !/^panicked at/ && $NF != "-" { split($NF, p, ":"); print p[1] ":" p[2] }' "$name.txt" | sort -u >"$name.got"
}

fail=0
marked() { # <name>: its frames' lines are the `// frame` lines
  if ! diff -u want.txt "$1.got" >"$1.diff"; then
    echo "::error::$1: its frames' lines (+) are not the \`// frame\` lines (-)"
    cat "$1.diff"
    fail=1
  fi
}

for split in "${splits[@]}"; do
  for level in 2 line-tables-only; do
    llvm="llvm-$split-$level"
    build "$llvm" llvm llvm "$level" "$split"
    if [[ $split != off ]]; then
      marked "$llvm"
    elif [[ -s $llvm.got || $(grep -c ' -$' "$llvm.txt") -lt $(wc -l <want.txt) ]]; then
      echo "::error::$llvm: LLVM's backtrace has lines, or fewer functions than there are \`// frame\` lines"
      cat "$llvm.txt"
      fail=1
    fi
    for variant in "${variants[@]}"; do
      read -r dep main units <<<"$variant"
      name="$dep-$main-$units-$split-$level"
      flags=()
      if [[ $units != - ]]; then flags=(-C "codegen-units=$units"); fi
      build "$name" "$dep" "$main" "$level" "$split" ${flags[@]+"${flags[@]}"}
      if [[ $split != off ]]; then marked "$name"; fi
      if diff -u "$llvm.txt" "$name.txt"; then
        echo "$name: $(grep -Evc '^==|^panicked at' "$name.txt") frames, the same as LLVM's"
      else
        echo "::error::$name: the backend's frames (+) differ from LLVM's (-)"
        fail=1
      fi
    done
  done
  if $macos && [[ $split != off ]]; then
    name="optimized-$split"
    build "$name" clif clif 2 "$split" -C opt-level=3
    if [[ $(wc -l <"$name.got") -ge 5 && -z $(comm -13 want.txt "$name.got") ]]; then
      echo "$name: $(wc -l <"$name.got" | tr -d ' ') lines, each a \`// frame\` line"
    else
      echo "::error::$name: fewer than 5 lines, or lines that are not \`// frame\` lines:"
      comm -13 want.txt "$name.got"
      fail=1
    fi
  fi
done
exit "$fail"
