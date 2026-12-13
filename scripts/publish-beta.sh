#!/usr/bin/env bash
# Run only after main CI and every signed binary package have succeeded.
set -euo pipefail

version="${1:?expected a beta version}"
cd "${2:?expected a directory of signed packages}"
if [[ "${GITHUB_EVENT_NAME:-}" != push || "${GITHUB_REF:-}" != refs/heads/main ||
      "${GITHUB_REPOSITORY:-}" != moltis-org/moltis || ! "$GITHUB_SHA" =~ ^[0-9a-f]{40}$ ||
      ! "$version" =~ ^[0-9]{8}\.0-beta\.[0-9]+$ || "${version##*.}" != "$GITHUB_RUN_NUMBER" ]]; then
  echo "Refusing to publish outside the matching main push" >&2
  exit 1
fi

# Only publish the expected packages. The signing action skips missing globs.
packages=(
  moltis-"$version"-{aarch64,x86_64}-{apple-darwin,unknown-linux-gnu}.tar.gz
  "moltis-$version-x86_64-pc-windows-msvc.exe"
  "moltis-$version-macos.app.zip"
  "moltis-desktop-$version-macos.app.zip"
  "moltis-desktop-$version-macos.dmg"
  moltis-desktop-"$version"-{aarch64,x86_64}.AppImage
)
files=()
for package in "${packages[@]}"; do
  for file in "$package"{,.sha256,.sha512,.sig,.crt}; do
    if [[ ! -s "$file" || -L "$file" ]]; then
      echo "Missing or invalid beta asset: $file" >&2
      exit 1
    fi
    files+=("$file")
  done
  sha256sum --check --strict "$package.sha256"
  sha512sum --check --strict "$package.sha512"
done

# Moonframe looks for this exact filename before installing a DMG.
sha256sum "${packages[@]}" > SHA256SUMS
files+=(SHA256SUMS)

repo="$GITHUB_REPOSITORY"
manifest="repos/$repo/contents/website/releases.json"
# Read main after packaging, since a stable release may have shipped meanwhile.
# The contents API checks the blob SHA again on write.
blob=$(gh api "$manifest?ref=main")
current=$(jq -er '.content | @base64d | fromjson' <<< "$blob")
previous=$(jq -r '.unstable.version // ""' <<< "$current")
if [[ "$previous" =~ ^[0-9]{8}\.0-beta\.([0-9]+)$ ]] && (( BASH_REMATCH[1] >= GITHUB_RUN_NUMBER )); then
  echo "Beta channel is already at $previous"
  exit 0
fi

# A retry after a failed manifest write must reuse the published assets.
view_beta() {
  gh release view "$version" --repo "$repo" --json isDraft,isPrerelease,targetCommitish,assets,url
}
if ! release=$(view_beta 2>/dev/null); then
  gh release create "$version" "${files[@]}" --repo "$repo" --target "$GITHUB_SHA" \
    --prerelease --latest=false --title "Moltis $version (beta)" \
    --notes "Built from $GITHUB_SHA. For macOS, download moltis-desktop-$version-macos.dmg for the universal Moltis Desktop app. The Swift app is moltis-$version-macos.app.zip."
  release=$(view_beta)
fi

expected=$(printf '%s\n' "${files[@]}" | jq -R . | jq -s 'sort')
url=$(jq -er --arg sha "$GITHUB_SHA" --argjson expected "$expected" '
  select(.isPrerelease and (.isDraft | not) and .targetCommitish == $sha
    and ([.assets[].name] | sort) == $expected) | .url' <<< "$release")
tag_sha=$(gh api "repos/$repo/git/ref/tags/$version" --jq '.object.sha')
[[ "$tag_sha" == "$GITHUB_SHA" ]] || { echo "Beta tag points at another commit" >&2; exit 1; }

content=$(jq --arg version "$version" --arg url "$url" \
  '.unstable = {version: $version, release_url: $url}' <<< "$current" | base64 -w0)
gh api --method PUT "$manifest" -f branch=main -f sha="$(jq -er .sha <<< "$blob")" \
  -f message="chore(release): advance beta channel to $version" -f content="$content" --silent
