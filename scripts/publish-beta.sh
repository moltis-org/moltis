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
repo="$GITHUB_REPOSITORY"
files=(SHA256SUMS)
for package in "${packages[@]}"; do
  files+=("$package"{,.sha256,.sha512,.sig,.crt})
done

fail() {
  echo "$*" >&2
  exit 1
}

verify_packages() {
  local file package
  for file in "${files[@]:1}"; do
    [[ -s "$file" && ! -L "$file" ]] || fail "Missing or invalid beta asset: $file"
  done
  for package in "${packages[@]}"; do
    # Bind checksums to this exact filename. Windows can use a binary
    # marker and CRLF where Linux and macOS use a space and LF.
    sha256sum "$package" | cmp - <(sed 's/\r$//;s/ \*/  /' "$package.sha256")
    sha512sum "$package" | cmp - <(sed 's/\r$//;s/ \*/  /' "$package.sha512")
    cosign verify-blob --certificate "$package.crt" --signature "$package.sig" \
      --certificate-identity "https://github.com/$repo/.github/workflows/binary-packages.yml@refs/heads/main" \
      --certificate-oidc-issuer https://token.actions.githubusercontent.com \
      --certificate-github-workflow-trigger push \
      --certificate-github-workflow-sha "$GITHUB_SHA" "$package"
  done
}

# GitHub supplies the SHA-256 of each uploaded asset, including sidecars.
asset_digests() {
  sha256sum "${files[@]}" | jq -Rn '
    [inputs | split("  ") | {key: .[1], value: ("sha256:" + .[0])}] | from_entries'
}

verify_packages
# Moonframe expects this exact filename before installing a DMG.
[[ ! -L SHA256SUMS ]] || fail "Invalid checksum manifest"
sha256sum "${packages[@]}" > SHA256SUMS
expected=$(asset_digests)

manifest="repos/$repo/contents/website/releases.json"
blob=$(gh api "$manifest?ref=main")
current=$(jq -er '.content | @base64d | fromjson' <<< "$blob")
previous=$(jq -r '.unstable.version // ""' <<< "$current")
if [[ "$previous" =~ ^[0-9]{8}\.0-beta\.([0-9]+)$ ]] && (( BASH_REMATCH[1] >= GITHUB_RUN_NUMBER )); then
  echo "Beta channel is already at $previous"
  exit 0
fi

# A draft may not have a Git tag yet. Look up both in one request and
# distinguish a missing release from a failed API call.
lookup() {
  # shellcheck disable=SC2016 # The dollar-prefixed names are GraphQL variables.
  gh api graphql -f tag="$version" -f ref="refs/tags/$version" -f query='
    query($tag: String!, $ref: String!) {
      repository(owner: "moltis-org", name: "moltis") {
        ref(qualifiedName: $ref) { target { oid } }
        release(tagName: $tag) { databaseId }
      }
    }' | jq -er '.data.repository'
}

state=$(lookup)
if jq -e '.release == null' <<< "$state" >/dev/null; then
  jq -e '.ref == null' <<< "$state" >/dev/null || fail "Beta tag exists without a release"
  gh release create "$version" --repo "$repo" --target "$GITHUB_SHA" --draft \
    --prerelease --latest=false --title "Moltis $version (beta)" \
    --notes "Built from $GITHUB_SHA. For macOS, download moltis-desktop-$version-macos.dmg for the universal Moltis Desktop app. The Swift app is moltis-$version-macos.app.zip."
  state=$(lookup)
fi
tag_sha=$(jq -r '.ref.target.oid // ""' <<< "$state")
[[ -z "$tag_sha" || "$tag_sha" == "$GITHUB_SHA" ]] || fail "Beta tag points at another commit"
id=$(jq -er '.release.databaseId | numbers' <<< "$state")
endpoint="repos/$repo/releases/$id"

read_release() {
  gh api "$endpoint" | jq -er --arg version "$version" --arg sha "$GITHUB_SHA" '
    select(.prerelease and .tag_name == $version and .target_commitish == $sha)'
}

release=$(read_release)
draft=$(jq -r .draft <<< "$release")
if [[ "$draft" != true && "$tag_sha" != "$GITHUB_SHA" ]]; then
  fail "Published beta has no matching tag"
fi

# A new workflow attempt can produce different signatures. Replace stale
# assets only in an unpublished draft. Never overwrite a published asset.
plan=$(jq -er --argjson expected "$expected" '
  .assets as $assets | [$assets[].name] as $names |
  if ($names - ($expected | keys)) != [] then error("unexpected beta assets") else
    {missing: (($expected | keys) - $names),
     changed: [$assets[] | select(.state != "uploaded" or .digest != $expected[.name]) | .name]}
  end' <<< "$release")
mapfile -t missing < <(jq -r '.missing[]' <<< "$plan")
mapfile -t changed < <(jq -r '.changed[]' <<< "$plan")
if (( ${#changed[@]} )); then
  if [[ "$draft" == true ]]; then
    gh release upload "$version" --repo "$repo" --clobber "${changed[@]}"
  else
    # Recheck a completed release after a failed manifest write, even when
    # the build jobs were rerun. Never mix two different published builds.
    (( ${#missing[@]} == 0 )) || fail "Published beta conflicts with these packages"
    saved=$(mktemp -d)
    trap 'rm -rf "$saved"' EXIT
    gh release download "$version" --repo "$repo" --dir "$saved"
    cd "$saved"
    verify_packages
    sha256sum "${packages[@]}" | cmp - SHA256SUMS
    expected=$(asset_digests)
  fi
fi
if (( ${#missing[@]} )); then
  gh release upload "$version" --repo "$repo" "${missing[@]}"
fi

check_assets() {
  jq -e --argjson expected "$expected" '
    (.assets | length) == ($expected | length) and
    (all(.assets[]; .state == "uploaded")) and
    ([.assets[] | {key:.name, value:.digest}] | from_entries) == $expected' >/dev/null \
    || fail "Incomplete or mismatched beta upload"
}

release=$(read_release)
check_assets <<< "$release"
if [[ "$draft" == true ]]; then
  jq -e '.draft' <<< "$release" >/dev/null || fail "Draft changed during upload"
  gh api --method PATCH "$endpoint" -F draft=false -F prerelease=true -f make_latest=false --silent
  release=$(read_release)
  check_assets <<< "$release"
fi
url=$(jq -er 'select(.draft == false) | .html_url' <<< "$release")
tag_sha=$(gh api "repos/$repo/git/ref/tags/$version" --jq '.object.sha')
[[ "$tag_sha" == "$GITHUB_SHA" ]] || fail "Beta tag points at another commit"

content=$(jq --arg version "$version" --arg url "$url" \
  '.unstable = {version: $version, release_url: $url}' <<< "$current" | base64 -w0)
gh api --method PUT "$manifest" -f branch=main -f sha="$(jq -er .sha <<< "$blob")" \
  -f message="chore(release): advance beta channel to $version" -f content="$content" --silent
