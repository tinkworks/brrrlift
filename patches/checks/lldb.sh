#!/usr/bin/env bash
# debugger.sh's check for macOS, with lldb. Builds debugger.rs with `-g`, with LLVM and with the Cranelift backend, with
# the debuginfo left in the object files (`split-debuginfo=unpacked`) and in a .dSYM (`packed`; with `off` LLVM has none
# either), and drives lldb through each: a breakpoint on the `// break` line, `bt 2`, `next`, `step` into a closure,
# `finish` with its value, `next`, and `finish` back into `main`. Fails unless that transcript, addresses, argument
# lists and columns taken out, is the same on both. Then lldb-statics.rs: both must print its statics' values.
#
#   lldb.sh <toolchain> <backend.dylib> <empty work directory>
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <toolchain> <backend> <work directory>" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
here=$(cd "$(dirname "$0")" && pwd)
xcrun --find lldb >/dev/null || { echo "::error::lldb is not installed"; exit 1; }

mkdir -p "$work"
cp "$here/debugger.rs" "$here/lldb-statics.rs" "$work/"
cd "$work"

# macOS has no `timeout`. After <seconds> this stops the command and every process under it, and exits 124: lldb's
# debugserver and the program would go on without lldb.
limited() { # <seconds> <command...>
  perl -e '
    my $limit = shift;
    my $child = fork // die "fork: $!\n";
    if (!$child) { exec @ARGV or die "$ARGV[0]: $!\n" }
    $SIG{ALRM} = sub {
      my %under;
      for (`ps -axo pid=,ppid=`) { my ($pid, $parent) = split; push @{$under{$parent}}, $pid }
      my @all = ($child);
      for (my $i = 0; $i < @all; $i++) { push @all, @{$under{$all[$i]} // []} }
      kill "KILL", @all;
      exit 124;
    };
    alarm $limit;
    waitpid $child, 0;
    exit($? & 127 ? 128 + ($? & 127) : $? >> 8);
  ' "$@"
}

session() { # <program> <source> <lldb commands...>
  local program=$1 source=$2 line command code=0
  shift 2
  line=$(grep -n '// break$' "$source" | cut -d: -f1)
  [[ $line =~ ^[0-9]+$ ]] || { echo "::error::$source needs exactly one \`// break\` line"; return 1; }
  # One-shot: LLVM's code has several places on the line, and the breakpoint would stop `next` at each.
  local args=(-o "breakpoint set --one-shot true --file $source --line $line" -o run)
  for command in "$@"; do args+=(-o "$command"); done
  limited 120 xcrun lldb --no-lldbinit --batch "${args[@]}" -o kill "./$program" >"$program.out" 2>&1 || code=$?
  [[ $code -ne 124 ]] || { cat "$program.out"; echo "::error::$program: lldb took over 120 seconds"; return 1; }
  sed -nE -e '/^Return value: /p' -e '/^\([a-z ]+\) (LIMIT|COUNT) = /p' \
    -e 's/^.*frame #([0-9]+): 0x[0-9a-f]+ [^`]*`(.*) at ([^ :]+:[0-9]+).*$/#\1 \2 at \3/p' "$program.out" |
    sed -E 's/\([^()]*\) at / at /' >"$program.txt"
}

fail=0
line=$(grep -n '// break$' debugger.rs | cut -d: -f1)
for split in unpacked packed; do
  for b in llvm clif; do
    flags=(-g -C "split-debuginfo=$split")
    if [[ $b == clif ]]; then flags+=(-Zcodegen-backend="$backend"); fi
    for source in debugger lldb-statics; do
      RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 "${flags[@]}" "$source.rs" -o "$source-$split-$b"
    done
    session "debugger-$split-$b" debugger.rs 'bt 2' next step 'bt 2' finish next finish 'bt 1'
    session "lldb-statics-$split-$b" lldb-statics.rs 'target variable LIMIT COUNT'
  done
  steps="debugger-$split"
  if grep -qx "#0 debugger::work at debugger.rs:$line" "$steps-llvm.txt" && [[ $(grep -c '^Return value: ' "$steps-llvm.txt") -ge 2 ]] &&
    diff -u "$steps-llvm.txt" "$steps-clif.txt"; then
    echo "lldb, $split: the breakpoint, the stack and each step stop at the same function and line on both"
  else
    cat "$steps-llvm.out" "$steps-clif.out"
    echo "::error::lldb, $split: the backend (+) stops elsewhere than LLVM (-), or LLVM's session is not as expected"
    fail=1
  fi
  for b in llvm clif; do
    for want in 'LIMIT = 4242' 'COUNT = 4319'; do
      grep -q " $want\$" "lldb-statics-$split-$b.txt" ||
        { cat "lldb-statics-$split-$b.out"; echo "::error::lldb, $split, $b: doesn't show $want"; fail=1; }
    done
  done
done
exit "$fail"
