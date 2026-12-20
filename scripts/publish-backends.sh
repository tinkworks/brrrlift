#!/usr/bin/env bash
# Publishes the backends in a directory as a NEW release of brrrlift, and never touches a published one.
#
#   DRY_RUN=true scripts/publish-backends.sh 1.100.1 dist     # prints the tag and files, changes nothing
#   scripts/publish-backends.sh 1.100.1 dist                  # needs GH_TOKEN (contents: write) and GH_REPO
#   BUILD=1 scripts/publish-backends.sh 1.100.1 dist          # fails: rustc-1.100.1 is published
#
# A release's files are pinned by SHA-256 elsewhere, so a published file must never change. The tag is the next
# build: `rustc-1.100.1` first, then `rustc-1.100.1-2`, `-3`, ... The release is a draft until every file is up, then
# published: a run that stops half way leaves a draft, which downloads cannot see and the next run replaces.
# Nothing here overwrites an asset (no --clobber) or edits a published release's files.
set -euo pipefail

toolchain=${1:?usage: publish-backends.sh <toolchain> <dir>}
dir=${2:?usage: publish-backends.sh <toolchain> <dir>}
dry=${DRY_RUN:-false}
[[ "$toolchain" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "::error::$toolchain is not a stable version"; exit 1; }
[[ "$dry" == true || "$dry" == false ]] || { echo "::error::DRY_RUN is true or false, not $dry"; exit 1; }

shopt -s nullglob
files=("$dir"/*)
((${#files[@]} > 0)) || { echo "::error::$dir has no files to publish"; exit 1; }
[[ -f "$dir/SHA256SUMS" ]] || { echo "::error::$dir has no SHA256SUMS"; exit 1; }

base="rustc-$toolchain"
newest=0
stale_draft=false
# Lines of `<tag> <true|false: draft>`. Every release of this toolchain counts, so a number is never used twice.
listing=$(gh release list --limit 1000 --json tagName,isDraft --jq '.[] | "\(.tagName) \(.isDraft)"')
while read -r tag draft; do
  if [[ "$tag" == "$base" ]]; then n=1
  elif [[ "$tag" =~ ^${base//./\\.}-([2-9]|[1-9][0-9]+)$ ]]; then n=${BASH_REMATCH[1]}
  else continue; fi
  if [[ "$draft" == true ]]; then continue; fi
  ((n > newest)) && newest=$n
done <<<"$listing"
# BUILD names a build to publish; the default is the next one. Naming one that is published fails below.
next=${BUILD:-$((newest + 1))}
[[ "$next" =~ ^[1-9][0-9]*$ ]] || { echo "::error::BUILD is a build number such as 2, not $next"; exit 1; }
if ((next == 1)); then tag=$base; else tag="$base-$next"; fi
if grep -qx "$tag true" <<<"$listing"; then stale_draft=true; fi

echo "release $tag (builds so far: $newest), files:"
printf '  %s\n' "${files[@]##*/}"
cat "$dir/SHA256SUMS"
if [[ "$dry" == true ]]; then
  echo "dry run: nothing created or uploaded"
  exit 0
fi

# Never write over a published release: the tag above is new unless BUILD named an old one, and this refuses then.
if grep -qx "$tag false" <<<"$listing"; then
  echo "::error::release $tag is published; its files are never replaced"
  exit 1
fi
# A draft of this tag is an earlier run that stopped half way: nobody could download from it. Start again.
if [[ "$stale_draft" == true ]]; then gh release delete "$tag" --yes; fi

gh release create "$tag" --draft --target "${GITHUB_SHA:-HEAD}" --title "Cranelift backend for rustc $toolchain (build $next)" \
  --notes "Upstream rustc_codegen_cranelift, built from rustc $toolchain's own source commit, build $next. Its files never change: pin this tag, \`brrrlift install --toolchain $toolchain --tag $tag\`."
gh release upload "$tag" "${files[@]}"
count=$(gh release view "$tag" --json assets --jq '.assets | length')
((count == ${#files[@]})) || { echo "::error::$tag has $count of ${#files[@]} files: left as a draft"; exit 1; }
gh release edit "$tag" --draft=false
echo "published $tag"
