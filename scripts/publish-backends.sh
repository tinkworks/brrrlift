#!/usr/bin/env bash
# Publishes the backends in a directory as a NEW release of brrrlift, and never touches a published one.
#
#   DRY_RUN=true scripts/publish-backends.sh 1.100.1 dist     # prints the tag and files, changes nothing
#   scripts/publish-backends.sh 1.100.1 dist                  # needs GH_TOKEN (contents: write) and GH_REPO
#
# A release's files are pinned by SHA-256 elsewhere, so a published file must never change. The tag is the next
# build: `rustc-1.100.1` first, then `rustc-1.100.1-2`, `-3`, ... The release is a draft until every file is up, then
# published: a run that stops half way leaves a draft, which downloads cannot see and the next run replaces.
# The number is always the newest published release or git tag of the toolchain plus one, so there is no gap.
# Nothing here overwrites an asset (no --clobber) or edits a published release's files.
set -euo pipefail

toolchain=${1:?usage: publish-backends.sh <toolchain> <dir>}
dir=${2:?usage: publish-backends.sh <toolchain> <dir>}
dry=${DRY_RUN:-false}
: "${GH_REPO:?GH_REPO is owner/name}"
[[ "$toolchain" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "::error::$toolchain is not a stable version"; exit 1; }
[[ "$dry" == true || "$dry" == false ]] || { echo "::error::DRY_RUN is true or false, not $dry"; exit 1; }

shopt -s nullglob
files=("$dir"/*)
((${#files[@]} > 0)) || { echo "::error::$dir has no files to publish"; exit 1; }
[[ -f "$dir/SHA256SUMS" ]] || { echo "::error::$dir has no SHA256SUMS"; exit 1; }

base="rustc-$toolchain"
newest=0
declare -A published=()
stale_draft=false
# Lines of `<tag> <true|false: draft>`; the tags' lines end in `tag`.
listing=$(gh release list --limit 1000 --json tagName,isDraft --jq '.[] | "\(.tagName) \(.isDraft)"')
# A git tag outlives a deleted release, so its number is taken too.
tags=$(gh api "repos/$GH_REPO/git/matching-refs/tags/$base" --jq '.[].ref | sub("^refs/tags/"; "") | . + " tag"')
while read -r tag draft; do
  if [[ "$tag" == "$base" ]]; then n=1
  elif [[ "$tag" =~ ^${base//./\\.}-([2-9]|[1-9][0-9]{0,8})$ ]]; then n=${BASH_REMATCH[1]}
  else continue; fi
  if [[ "$draft" == true ]]; then continue; fi
  ((n > newest)) && newest=$n
  [[ "$draft" == false ]] && published[$n]=1
done <<<"$listing"$'\n'"$tags"
# A downloader finds the newest build by walking up from build 1, so every number up to the newest needs a published
# release. A deleted release (or a tag left without one) is a gap no later build can fill: published releases and their
# tags are never deleted.
for ((n = 1; n <= newest; n++)); do
  [[ -n "${published[$n]:-}" ]] || { echo "::error::build $n of $base has no published release (deleted?): releases are never deleted, so this needs the owner"; exit 1; }
done
next=$((newest + 1))
if ((next == 1)); then tag=$base; else tag="$base-$next"; fi
if grep -qx "$tag true" <<<"$listing"; then stale_draft=true; fi

echo "release $tag (builds so far: $newest), files:"
printf '  %s\n' "${files[@]##*/}"
cat "$dir/SHA256SUMS"
if [[ "$dry" == true ]]; then
  echo "dry run: nothing created or uploaded"
  exit 0
fi

# Never write over a published release or a used tag: the number above is new, so this only fires in a race.
if grep -qxE "$tag (false|tag)" <<<"$listing"$'\n'"$tags"; then
  echo "::error::release $tag exists; its files are never replaced"
  exit 1
fi
# A draft of this tag is an earlier run that stopped half way: nobody could download from it. Start again.
# Found by its id, and checked to be a draft right before it goes: a published release is never deleted.
if [[ "$stale_draft" == true ]]; then
  ids=$(gh api "repos/$GH_REPO/releases" --paginate --jq ".[] | select(.tag_name == \"$tag\" and .draft) | .id")
  for id in $ids; do
    [[ "$(gh api "repos/$GH_REPO/releases/$id" --jq .draft)" == true ]] || { echo "::error::release $id is not a draft"; exit 1; }
    gh api --method DELETE "repos/$GH_REPO/releases/$id"
  done
fi

gh release create "$tag" --draft --target "${GITHUB_SHA:-HEAD}" --title "Cranelift backend for rustc $toolchain (build $next)" \
  --notes "Upstream rustc_codegen_cranelift, built from rustc $toolchain's own source commit, build $next. Its files never change: pin this tag, \`brrrlift install --toolchain $toolchain --tag $tag\`."
gh release upload "$tag" "${files[@]}"
count=$(gh release view "$tag" --json assets --jq '.assets | length')
((count == ${#files[@]})) || { echo "::error::$tag has $count of ${#files[@]} files: left as a draft"; exit 1; }
gh release edit "$tag" --draft=false
echo "published $tag"
