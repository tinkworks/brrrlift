#!/bin/bash
# Run inside brrrlift's wrapper (as the RUSTC_WRAPPER cargo had): `$1` is rustc and the rest its arguments, which
# already carry -Zcodegen-backend=<cranelift>. A crate the profile optimizes (opt-level 1, 2, 3, s or z) keeps LLVM:
# the flag is dropped. Only opt-level 0 crates, which LLVM would not optimize either, go to Cranelift.
rustc=$1; shift
optimized=0
for a in "$@"; do
  case $a in opt-level=[123sz] | -Copt-level=[123sz]) optimized=1 ;; esac
done
if [ $optimized = 1 ]; then
  args=()
  for a in "$@"; do case $a in -Zcodegen-backend=*) ;; *) args+=("$a") ;; esac; done
  exec "$rustc" "${args[@]}"
fi
exec "$rustc" "$@"
