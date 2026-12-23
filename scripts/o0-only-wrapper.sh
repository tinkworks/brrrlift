#!/bin/bash
# The "mixed" experiment of docs/ci-jobs.md, which brrrlift measured and does not build in (it didn't pay):
# `RUSTC_WRAPPER=scripts/o0-only-wrapper.sh brrrlift cargo --all-cranelift ...` runs it inside brrrlift's wrapper.
# `$1` is rustc and the rest its arguments, which already carry -Zcodegen-backend=<cranelift>. A crate the profile
# optimizes (opt-level 1, 2, 3, s or z, as cargo passes it) keeps LLVM: the flag is dropped.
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
