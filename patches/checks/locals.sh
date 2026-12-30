#!/usr/bin/env bash
# Builds locals.rs with `-g`, with LLVM and with the Cranelift backend, and prints the arguments and local variables of
# its functions in gdb on Linux and in lldb on macOS: at each of its calls of `stop`, in the three functions around it,
# and then step by step through the whole program. locals.py compares the two builds: every value the backend's shows must be one LLVM's shows there, and
# each variable that locals.rs asks for must have its value (or none, where the backend must not show one). The `str`,
# slice, `dyn` and struct with such a tail that a closure captured must be at the address the program has for each. Then:
# `llvm-dwarfdump --verify` finds no errors in the backend's objects, `debug = 1` has no variables, and the object of a
# function with many variables isn't much larger than LLVM's.
# Then locals.rs and optimized.rs built with `-O` on the backend: what a variable shows, at each stop and, in optimized.rs, at
# each instruction, must be what it holds there in LLVM's build without optimizations.
# Then dependent.rs, a program without optimizations that uses dependency.rs's generic functions, with that dependency built
# with `-O` and without: no variable shows the value of another one that rustc gave its place to.
#
#   locals.sh <toolchain> <backend> <empty work directory>
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <toolchain> <backend> <work directory>" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=patches/checks/limited.sh
source "$here/limited.sh"

dwarfdump=()
if [[ $(uname) == Darwin ]]; then
  debugger=lldb
  xcrun --find lldb >/dev/null || { echo "::error::lldb is not installed"; exit 1; }
  dwarfdump=(xcrun dwarfdump)
else
  debugger=gdb
  command -v gdb >/dev/null || { echo "::error::gdb is not installed"; exit 1; }
  for d in llvm-dwarfdump $(compgen -c llvm-dwarfdump- | sort -t- -k3 -n -r); do
    if command -v "$d" >/dev/null; then dwarfdump=("$d"); break; fi
  done
fi
[[ ${#dwarfdump[@]} -gt 0 ]] || { echo "::error::llvm-dwarfdump is not installed"; exit 1; }
command -v python3 >/dev/null || { echo "::error::python3 is not installed"; exit 1; }

mkdir -p "$work"
cp "$here/locals.rs" "$here/optimized.rs" "$here/dependency.rs" "$here/dependent.rs" "$work/"
cd "$work"
sysroot=$(rustup run "$toolchain" rustc --print sysroot)

compile() { # <output> <flags...>
  local out=$1
  shift
  RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 "$@" "$program.rs" -o "$out"
}
program=locals

# The variables whose address locals.rs passes to `is_at`, in the order of the calls.
behind=(text items object record items text)

# The functions of optimized.rs, each with a breakpoint: `nexti` goes over a call unless it meets one there.
functions=(joined chosen overwritten moved nested changed unread traded returned swapped)

# More rounds than either build needs: the ones after the program's end print nothing locals.py reads.
gdb_session() { # <stops, steps, addresses or instructions> <program>
  local args=(-ex 'set pagination off' -ex 'set debuginfod enabled off' -ex 'set print frame-arguments none'
    -ex 'set print elements 20' -ex 'set print symbol off') show=(-ex 'echo ==variables\n' -ex 'info args' -ex 'info locals' -ex 'echo ==end\n')
  if [[ $1 == stops ]]; then
    args+=(-ex "break ${library:-$program}::stop" -ex run)
    for ((i = 0; i < 110; i++)); do
      for f in 1 2 3; do args+=(-ex "frame $f" "${show[@]}"); done
      args+=(-ex continue)
    done
  elif [[ $1 == addresses ]]; then
    args+=(-ex 'break locals::is_at' -ex run)
    for name in "${behind[@]}"; do
      args+=(-ex 'frame 0' -ex "echo ==passed $name\n" -ex 'print pointer'
        -ex 'frame 1' -ex "echo ==shown $name\n" -ex "print &$name" -ex 'echo ==end\n' -ex continue)
    done
  elif [[ $1 == instructions ]]; then
    for name in "${functions[@]}"; do args+=(-ex "break $program::$name"); done
    args+=(-ex run)
    for ((i = 0; i < 1500; i++)); do args+=(-ex 'frame 0' "${show[@]}" -ex nexti); done
  else
    args+=(-ex 'skip -rfu ^(std|core|alloc)::' -ex 'break locals::main' -ex run)
    for ((i = 0; i < 1500; i++)); do args+=(-ex 'frame 0' "${show[@]}" -ex step); done
  fi
  limited 280 rustup run "$toolchain" rust-gdb -q -nx -batch "${args[@]}" "$2"
}

lldb_session() { # <stops, steps, addresses or instructions> <program>
  # What rust-lldb does: load rustc's formatters first.
  # The commands are in a file: lldb writes those of `-o` into a pipe before it reads any, and waits forever once they
  # are more than the pipe holds (64 KiB). Those after the program's end fail, which must not stop the ones before it.
  local commands=() args=(--no-lldbinit --batch --one-line-before-file "command script import \"$sysroot/lib/rustlib/etc/lldb_lookup.py\""
    --one-line-before-file 'settings set interpreter.stop-command-source-on-error false' --source "$2.$1.lldb")
  if [[ $1 == stops ]]; then
    commands+=("breakpoint set --name ${library:-$program}::stop" run)
    for ((i = 0; i < 110; i++)); do
      for f in 1 2 3; do commands+=("frame select $f" 'frame variable'); done
      commands+=(continue)
    done
  elif [[ $1 == addresses ]]; then
    commands+=('breakpoint set --name locals::is_at' run)
    for name in "${behind[@]}"; do
      commands+=('frame select 0' "script print('==passed $name')" 'frame variable pointer'
        'frame select 1' "script print('==shown $name')" "frame variable &$name" "script print('==end')" continue)
    done
  elif [[ $1 == instructions ]]; then
    for name in "${functions[@]}"; do commands+=("breakpoint set --name $program::$name"); done
    commands+=(run)
    for ((i = 0; i < 1500; i++)); do commands+=('frame select 0' 'frame variable' 'thread step-inst-over'); done
  else
    commands+=('settings set target.process.thread.step-avoid-regexp ^(std|core|alloc|<alloc|<core|<std|<&|<bool|<.. as core)'
      'breakpoint set --name locals::main' run)
    for ((i = 0; i < 1500; i++)); do commands+=('frame select 0' 'frame variable' 'thread step-in'); done
  fi
  printf '%s\n' "${commands[@]}" >"$2.$1.lldb"
  limited 280 xcrun lldb "${args[@]}" "$2"
}

fail=0
session() { # <mode> <program>, whose transcript is <program>.<mode>
  local code=0
  "${debugger}_session" "$1" "./$2" >"$2.$1" 2>&1 || code=$?
  # Commands after the program's end fail, and so may the debugger then.
  [[ $code -ne 124 ]] || { tail -50 "$2.$1"; echo "::error::$debugger on $2 took over 280 seconds"; fail=1; }
}
compile llvm -g
compile clif -g -Zcodegen-backend="$backend"
for mode in stops steps addresses; do
  for b in llvm clif; do session "$mode" "$b"; done
  python3 -I "$here/locals.py" "$mode" locals.rs "llvm.$mode" "clif.$mode" || fail=1
done

# Optimized, as rustc does it and without MIR inlining, which leaves few of a small program's functions. LLVM's build isn't
# optimized: it shows what each variable holds.
compile inlined -g -O -Zcodegen-backend="$backend"
compile called -g -O -Zinline-mir=no -Zcodegen-backend="$backend"
for b in inlined called; do
  session stops "$b"
  python3 -I "$here/locals.py" optimized-stops locals.rs llvm.stops "$b.stops" || fail=1
done
program=optimized
compile optimized-llvm -g
compile optimized-inlined -g -O -Zcodegen-backend="$backend"
compile optimized-called -g -O -Zinline-mir=no -Zcodegen-backend="$backend"
for b in llvm inlined called; do session instructions "optimized-$b"; done
for b in inlined called; do
  python3 -I "$here/locals.py" instructions optimized.rs optimized-llvm.instructions "optimized-$b.instructions" || fail=1
done
for b in llvm called; do session stops "optimized-$b"; done
python3 -I "$here/locals.py" optimized-asked optimized.rs optimized-llvm.stops optimized-called.stops || fail=1

# LLVM's dependency isn't optimized: with `-O` it would show the values of joined variables too.
library=dependency
dependent() { # <output> <dependency's flags> <flags of both...>
  local out=$1 optimize=$2
  shift 2
  mkdir "$out-lib"
  program=dependency
  # shellcheck disable=SC2086 # `$optimize` is a flag or nothing.
  compile "$out-lib/libdependency.rlib" --crate-type rlib -g $optimize "$@"
  program=dependent
  compile "$out" -g --extern "dependency=$out-lib/libdependency.rlib" "$@"
  session stops "$out"
}
dependent dependent-llvm ''
dependent dependent-optimized -O -Zcodegen-backend="$backend"
dependent dependent-clif '' -Zcodegen-backend="$backend"
python3 -I "$here/locals.py" dependency-optimized dependency.rs dependent-llvm.stops dependent-optimized.stops || fail=1
python3 -I "$here/locals.py" dependency dependency.rs dependent-llvm.stops dependent-clif.stops || fail=1
library=
program=locals

mkdir objects limited
compile objects/clif -g -Zcodegen-backend="$backend" -C save-temps -C codegen-units=1
mkdir optimized
compile optimized/clif -g -O -Zcodegen-backend="$backend" -C save-temps -C codegen-units=1
compile limited/clif -C debuginfo=1 -Zcodegen-backend="$backend" -C save-temps -C codegen-units=1
for d in objects limited; do
  objects=("$d"/*.rcgu.o)
  [[ -e ${objects[0]} ]] || { echo "::error::rustc left no objects in $d"; exit 1; }
  "${dwarfdump[@]}" --debug-info "${objects[@]}" >"$d.txt"
done
for o in objects/*.rcgu.o optimized/*.rcgu.o; do
  "${dwarfdump[@]}" --verify "$o" >"$o.verify" 2>&1 || { cat "$o.verify"; echo "::error::$o has errors in its debug info"; fail=1; }
done
arguments=$(grep -c DW_TAG_formal_parameter objects.txt || true)
variables=$(grep -c DW_TAG_variable objects.txt || true)
if [[ $arguments -lt 60 || $variables -lt 60 ]]; then
  echo "::error::only $arguments arguments and $variables variables in the backend's debug info"
  fail=1
elif ! grep -q DW_TAG_subprogram limited.txt || grep -qE 'DW_TAG_(variable|formal_parameter|lexical_block)' limited.txt; then
  echo "::error::debug = 1 has no functions in its debug info, or variables"
  fail=1
else
  echo "DWARF: $arguments arguments and $variables variables, no errors; debug = 1 has functions and no variables"
fi

# Each `let` is a scope in the one before it, and each has code to drop its string: written out for every scope, that
# grows with the square of their number (23.7 MB for 1,000 of them, where LLVM's object has 0.3 MB).
lets() { # <how many>
  echo "#![allow(unused_variables)] pub fn many() {"
  for ((i = 0; i < $1; i++)); do echo "    let s$i = String::from(\"a\");"; done
  echo '}'
}
lets 1000 >many.rs
lets 12000 >deep.rs
object() { # <llvm or clif> <program>
  local flags=()
  if [[ $1 == clif ]]; then flags=(-Zcodegen-backend="$backend"); fi
  RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 --crate-type lib --emit obj -g -C codegen-units=1 \
    ${flags[@]+"${flags[@]}"} "$2.rs" -o "$2-$1.o"
}
object llvm many
object clif many
theirs=$(wc -c <many-llvm.o)
ours=$(wc -c <many-clif.o)
if [[ $ours -gt $((theirs * 3)) ]]; then
  echo "::error::1,000 variables are an object of $((ours / 1024)) KB, and $((theirs / 1024)) KB on LLVM"
  fail=1
else
  echo "1,000 variables: an object of $((ours / 1024)) KB, and $((theirs / 1024)) KB on LLVM"
fi
if object clif deep; then
  echo "12,000 variables: an object of $(($(wc -c <deep-clif.o) / 1024)) KB"
else
  echo "::error::a function with 12,000 variables doesn't compile"
  fail=1
fi
exit "$fail"
