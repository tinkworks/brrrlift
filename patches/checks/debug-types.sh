#!/usr/bin/env bash
# Builds debug-types.rs with `-g`, with LLVM and with the Cranelift backend, and prints each of its statics at the
# `// break` line, through rustc's wrappers and their pretty printers: in gdb (`print` and `ptype`) on Linux, and in
# lldb (`target variable`) on macOS, or on Linux too with `LLDB=<lldb>` set. Fails unless the backend's transcript is
# LLVM's, addresses taken out. Enums with a 128-bit tag must show as bytes, and `debug = 1` has no types. Then `llvm-dwarfdump --verify` checks every object the backend wrote, in one codegen
# unit and in 16.
#
#   debug-types.sh <toolchain> <backend> <empty work directory>
set -euo pipefail

[[ $# -eq 3 ]] || { echo "usage: $0 <toolchain> <backend> <work directory>" >&2; exit 2; }
toolchain=$1
backend=$2
work=$3
here=$(cd "$(dirname "$0")" && pwd)

# The tools, found before anything is built: a check that compares nothing is an error.
gdb=no lldb=() dwarfdump=()
if [[ $(uname) == Darwin ]]; then
  lldb=(xcrun lldb)
  dwarfdump=(xcrun dwarfdump)
else
  gdb=yes
  command -v gdb >/dev/null || { echo "::error::gdb is not installed"; exit 1; }
  if [[ -n ${LLDB:-} ]]; then lldb=("$LLDB"); fi
  for d in llvm-dwarfdump $(compgen -c llvm-dwarfdump- | sort -t- -k3 -n -r); do
    if command -v "$d" >/dev/null; then dwarfdump=("$d"); break; fi
  done
fi
[[ ${#dwarfdump[@]} -gt 0 ]] || { echo "::error::llvm-dwarfdump is not installed"; exit 1; }
if [[ ${#lldb[@]} -gt 0 ]]; then "${lldb[@]}" --version >/dev/null || { echo "::error::${lldb[*]} doesn't run"; exit 1; }; fi

mkdir -p "$work"
cp "$here/debug-types.rs" "$work/"
cd "$work"
line=$(grep -n '// break$' debug-types.rs | cut -d: -f1)
[[ $line =~ ^[0-9]+$ ]] || { echo "::error::debug-types.rs needs exactly one \`// break\` line"; exit 1; }
statics=$(sed -nE 's/^static (mut )?([A-Z_0-9]+):.*/\2/p' debug-types.rs)
count=$(($(wc -w <<<"$statics")))
[[ $count -gt 50 ]] || { echo "::error::found too few statics in debug-types.rs"; exit 1; }

rustup run "$toolchain" rustc --edition 2021 -g debug-types.rs -o llvm
RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 -g -Zcodegen-backend="$backend" debug-types.rs -o clif

# Addresses differ between the two builds. The backend also keeps its anonymous data's local symbols (`.Ldata12`), which
# gdb names after an address that points into one; the value is the same. Xcode's lldb warns once that it has no Rust
# plugin, at a moment of its own, so the warning lands in different places of the two transcripts, or in one only.
normalize() { sed -E -e '/^warning: This version of LLDB has no plugin for the language "rust"/d' -e 's/0x[0-9a-f]{5,}/0x_/g' -e 's/ <\.Ldata[0-9a-f]+>//g' -e 's/^\$[0-9]+ = //' -e 's/(^Process|process) [0-9]+/\1 _/'; }

fail=0
if [[ $gdb == yes ]]; then
  args=()
  for s in $statics; do args+=(-ex "echo == $s\n" -ex "print $s" -ex "ptype $s"); done
  for b in llvm clif; do
    rustup run "$toolchain" rust-gdb -q -nx -batch -ex 'set pagination off' -ex 'set debuginfod enabled off' \
      -ex 'set print elements 20' -ex "break debug-types.rs:$line" -ex run "${args[@]}" -ex kill "./$b" 2>&1 |
      sed -n '/^== /,$p' | normalize >"$b.gdb"
  done
  missing=0
  for want in 'debug_types::Point {x: 1, y: -2}' 'debug_types::Shape::Rect(3, 4)' \
    'core::option::Option<&debug_types::Point>::Some(0x_ <debug_types::POINT>)' '"hello, debugger"' \
    '&[u16](size=3) = {10, 20, 30}' 'Vec(size=3) = {4, 5, 6}' 'debug_types::Bits {int: 1065353216, float: 1}'; do
    grep -qxF "$want" llvm.gdb || { echo "::error::gdb on LLVM doesn't show $want"; missing=1; }
  done
  if [[ $missing -eq 0 && $(grep -c '^== ' llvm.gdb) -eq $count ]] && diff -u llvm.gdb clif.gdb; then
    echo "gdb: each of the $count statics prints and has the same type on both"
  else
    cat llvm.gdb
    echo "::error::gdb shows the backend's statics (+) other than LLVM's (-), or LLVM's session is not as expected"
    fail=1
  fi
fi

# After <seconds> this stops the command and every process under it (lldb's debugserver and the program would go on
# without lldb), and exits 124. lldb.sh's, as macOS has no `timeout`.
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

if [[ ${#lldb[@]} -gt 0 ]]; then
  # What rust-lldb does, with this lldb: load rustc's formatters first.
  sysroot=$(rustup run "$toolchain" rustc --print sysroot)
  args=(--no-lldbinit --batch --one-line-before-file "command script import \"$sysroot/lib/rustlib/etc/lldb_lookup.py\""
    -o "breakpoint set --one-shot true --file debug-types.rs --line $line" -o run)
  for s in $statics; do args+=(-o "target variable $s"); done
  for b in llvm clif; do
    code=0
    limited 120 "${lldb[@]}" "${args[@]}" -o kill "./$b" >"$b.lldb.out" 2>&1 || code=$?
    [[ $code -eq 0 ]] || { cat "$b.lldb.out"; echo "::error::lldb on $b failed or took over 120 seconds ($code)"; fail=1; }
    sed -n '/^(lldb) target variable/,$p' "$b.lldb.out" | normalize >"$b.lldb"
  done
  if grep -qxF '(debug_types::Point) POINT = {x:1, y:-2}' llvm.lldb &&
    grep -qF ') VEC = size=3 {' llvm.lldb &&
    [[ $(grep -c '^(lldb) target variable' llvm.lldb) -eq $count ]] && diff -u llvm.lldb clif.lldb; then
    echo "lldb: each of the $count statics prints the same on both"
  else
    cat llvm.lldb
    echo "::error::lldb shows the backend's statics (+) other than LLVM's (-), or LLVM's session is not as expected"
    fail=1
  fi
fi

# The backend's own objects: the linked binary also has std's DWARF, which LLVM wrote.
for cgus in 1 16; do
  mkdir "objects-$cgus"
  RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 -g -Zcodegen-backend="$backend" -C save-temps \
    -C codegen-units="$cgus" debug-types.rs -o "objects-$cgus/clif"
  objects=(objects-"$cgus"/*.rcgu.o)
  [[ ${#objects[@]} -gt "$cgus" ]] || { echo "::error::$cgus codegen unit(s) left ${#objects[@]} object(s)"; fail=1; }
  errors=0
  for o in "${objects[@]}"; do
    "${dwarfdump[@]}" --verify "$o" >"$o.verify" 2>&1 || { cat "$o.verify"; errors=$((errors + 1)); }
  done
  if [[ $errors -eq 0 ]]; then
    echo "DWARF: ${dwarfdump[*]} --verify finds no errors in the ${#objects[@]} objects of $cgus codegen unit(s)"
  else
    echo "::error::${dwarfdump[*]} --verify finds errors in $errors of the backend's ${#objects[@]} objects"
    fail=1
  fi
done

# An `Option<u128>` as bytes: described as LLVM does it, lldb shows a `Some` as `None`.
for want in 'OPTION u8[32]' 'NICHE u8[16]'; do
  found=0
  for o in objects-1/*.rcgu.o; do
    # Not `grep -q`: it stops reading at the first match, and pipefail then reports the writer's broken pipe.
    if "${dwarfdump[@]}" --name "${want% *}" "$o" | grep -F "DW_AT_type" | grep -F "\"${want#* }\"" >/dev/null; then found=1; fi
  done
  [[ $found -eq 1 ]] || { echo "::error::wide::${want% *} isn't ${want#* } in the backend's debug info"; fail=1; }
done

# `debug = 1` has functions and lines, no types or statics, as on LLVM.
mkdir objects-limited
RUSTC_BOOTSTRAP=1 rustup run "$toolchain" rustc --edition 2021 -C debuginfo=1 -Zcodegen-backend="$backend" -C save-temps \
  -C codegen-units=1 debug-types.rs -o objects-limited/clif
"${dwarfdump[@]}" --debug-info objects-limited/*.rcgu.o >limited.txt
if ! grep -q DW_TAG_subprogram limited.txt; then
  echo "::error::debug = 1 has no functions in its debug info"
  fail=1
elif grep -E 'DW_TAG_(variable|structure_type|enumeration_type|array_type|pointer_type)' limited.txt >limited.types; then
  echo "::error::debug = 1 has $(wc -l <limited.types) types or statics in its debug info"
  fail=1
else
  echo "debug = 1: functions, no types and no statics"
fi
exit "$fail"
