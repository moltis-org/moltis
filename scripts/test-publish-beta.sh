#!/usr/bin/env bash
# Exercise the real publisher without credentials or access to GitHub or Sigstore.
set -euo pipefail
publisher="$(cd "$(dirname "$0")" && pwd)/publish-beta.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
export PATH="$work:$PATH" GITHUB_EVENT_NAME=push GITHUB_REF=refs/heads/main
export GITHUB_REPOSITORY=moltis-org/moltis GITHUB_RUN_NUMBER=100
export GITHUB_SHA=0123456789012345678901234567890123456789
export version=20261213.0-beta.100
mkdir remote

cat > cosign <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
package="${!#}"
[[ "$*" == "verify-blob --certificate $package.crt --signature $package.sig "* ]]
[[ "$*" == *"--certificate-identity https://github.com/moltis-org/moltis/.github/workflows/binary-packages.yml@refs/heads/main "* ]]
[[ "$*" == *"--certificate-oidc-issuer https://token.actions.githubusercontent.com "* ]]
[[ "$*" == *"--certificate-github-workflow-trigger push --certificate-github-workflow-sha $GITHUB_SHA $package" ]]
[[ "$(< "$package.crt")" == "certificate $package" ]]
[[ "$(< "$package.sig")" == "signature $package" || "$(< "$package.sig")" == "rebuilt $package" ]]
echo "$package" >> "$0.verified"
MOCK

cat > gh <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
echo "$1 $2" >> calls
save() { jq "$@" release > updated && mv updated release; }
case "$1 $2" in
  "api --method")
    case "$3" in
      PUT)
        [[ "$4" == "repos/$GITHUB_REPOSITORY/contents/website/releases.json" ]]
        [[ "$*" == *"branch=main"* && "$*" == *"sha=original"* && ! -e conflict ]]
        jq -e '.draft == false and .prerelease' release >/dev/null
        for arg in "$@"; do
          if [[ "$arg" == content=* ]]; then
            base64 -d <<< "${arg#content=}" > manifest
          fi
        done
        ;;
      PATCH)
        [[ "$4" == "repos/$GITHUB_REPOSITORY/releases/42" ]]
        [[ "$*" == *"-F draft=false -F prerelease=true -f make_latest=false"* ]]
        jq -e '.draft and (.assets | length == 51)' release >/dev/null
        save '.draft = false'
        ;;
      *) exit 1 ;;
    esac
    ;;
  "api graphql")
    [[ ! -e api_failure ]]
    id=null
    sha=null
    if [[ -s release ]]; then
      id='{"databaseId":42}'
      if jq -e '.draft == false' release >/dev/null; then sha="$GITHUB_SHA"; fi
    fi
    jq -n --argjson release "$id" --arg sha "${TAG_SHA:-$sha}" \
      '{data:{repository:{release:$release,ref:(if $sha=="null" then null else {target:{oid:$sha}} end)}}}'
    ;;
  "api repos/$GITHUB_REPOSITORY/contents/website/releases.json?ref=main")
    jq -n --arg content "$(base64 -w0 manifest)" '{sha:"original", content:$content}'
    ;;
  "api repos/$GITHUB_REPOSITORY/git/ref/tags/$version") echo "${FINAL_SHA:-$GITHUB_SHA}" ;;
  "api repos/$GITHUB_REPOSITORY/releases/42") cat release ;;
  "release create")
    [[ ! -e release && "$3" == "$version" ]]
    [[ "$*" == *"--target $GITHUB_SHA --draft --prerelease --latest=false"* ]]
    jq -n --arg sha "$GITHUB_SHA" --arg tag "$version" \
      '{draft:true, prerelease:true, target_commitish:$sha, tag_name:$tag, assets:[], html_url:"https://example.org/beta"}' > release
    ;;
  "release upload")
    [[ "$3" == "$version" && "$4" == --repo && "$5" == "$GITHUB_REPOSITORY" ]]
    shift 5
    if [[ "$1" == --clobber ]]; then
      jq -e .draft release >/dev/null
      shift
    else
      jq -e --args '([.assets[].name] as $old | all($ARGS.positional[]; . as $n | $old | index($n) == null))' "$@" < release >/dev/null
    fi
    echo "$*" >> uploaded
    if [[ -e fail_upload ]]; then set -- "${@:1:7}"; fi
    cp "$@" remote/
    sha256sum remote/* | jq -Rn '[inputs | split("  remote/") | {name:.[1],digest:("sha256:" + .[0]),state:"uploaded"}]' > assets
    save --slurpfile assets assets '.assets = $assets[0]'
    [[ ! -e fail_upload ]]
    if [[ -e bad_digest ]]; then save '.assets[0].digest = "wrong"'; fi
    ;;
  "release download")
    [[ "$3" == "$version" && "$6" == --dir ]]
    cp remote/* "$7/"
    ;;
  *) exit 1 ;;
esac
MOCK
chmod +x gh cosign
echo '{"stable":{"version":"20261212.01"},"unstable":{"version":"20261212.0-beta.99"}}' > manifest
for suffix in x86_64-apple-darwin.tar.gz aarch64-apple-darwin.tar.gz \
              x86_64-unknown-linux-gnu.tar.gz aarch64-unknown-linux-gnu.tar.gz \
              x86_64-pc-windows-msvc.exe macos.app.zip; do
  echo payload > "moltis-$version-$suffix"
done
for suffix in macos.app.zip macos.dmg aarch64.AppImage x86_64.AppImage; do
  echo desktop > "moltis-desktop-$version-$suffix"
done
for file in moltis-*; do
  sha256sum "$file" > "$file.sha256"
  sha512sum "$file" > "$file.sha512"
  echo "signature $file" > "$file.sig"
  echo "certificate $file" > "$file.crt"
done
sed -i 's/  / */;s/$/\r/' ./*.exe.sha256 ./*.exe.sha512
echo unrelated > moltis-unrelated

reject() {
  if "$publisher" "$1" . > log 2>&1; then
    echo "Unexpected beta publication" >&2
    exit 1
  fi
}
GITHUB_REF=refs/heads/feature reject "$version"
GITHUB_EVENT_NAME=pull_request reject "$version"
GITHUB_REPOSITORY=someone/fork reject "$version"
reject 20261213.01
reject 20261213.0-beta.101
dmg="moltis-desktop-$version-macos.dmg"
for sidecar in sig crt sha256 sha512; do
  mv "$dmg.$sidecar" saved
  reject "$version"
  cp "moltis-$version-macos.app.zip.$sidecar" "$dmg.$sidecar"
  reject "$version"
  mv saved "$dmg.$sidecar"
done
echo corruption >> "$dmg"
reject "$version"
echo desktop > "$dmg"
[[ ! -e calls ]]
: > cosign.verified
touch api_failure
reject "$version"
[[ ! -e release && "$(sort -u cosign.verified | wc -l)" == 10 ]]
rm api_failure

# Simulate an interrupted first upload, then a retry with one corrupt asset.
touch fail_upload
reject "$version"
jq -e '.draft and (.assets | length == 7)' release >/dev/null
rm fail_upload
TAG_SHA=wrong reject "$version"
cp release partial
for edit in '.prerelease = false' '.target_commitish = "another"' '.tag_name = "other"' '.assets[0].name = "unexpected"'; do
  jq "$edit" partial > release
  reject "$version"
done
mv partial release
[[ "$(wc -l < uploaded)" == 1 ]]
touch bad_digest
reject "$version"
jq -e '.draft and (.assets | length == 51)' release >/dev/null
[[ "$(tail -1 uploaded | wc -w)" == 44 ]]
rm bad_digest
touch conflict
reject "$version"
[[ "$(tail -1 uploaded | wc -w)" == 1 ]]
jq -e '.draft == false' release >/dev/null
rm conflict
sha256sum --check --strict --quiet SHA256SUMS
[[ "$(wc -l < SHA256SUMS)" == 10 ]]
FINAL_SHA=wrong reject "$version"
jq -e '.unstable.version == "20261212.0-beta.99"' manifest >/dev/null

# Recover a missing published file without replacing already uploaded assets.
jq --arg file "$dmg" '.assets |= map(select(.name != $file))' release > partial
mv partial release
rm "remote/$dmg"
FINAL_SHA=wrong reject "$version"
[[ "$(tail -1 uploaded)" == "$dmg" ]]

# A rebuild after a manifest conflict must verify the original release.
: > calls
echo "rebuilt $dmg" > "$dmg.sig"
echo forged > "remote/$dmg.sig"
reject "$version"
echo "signature $dmg" > "remote/$dmg.sig"
"$publisher" "$version" . > log
jq -e --arg version "$version" '.stable == {version:"20261212.01"} and
  .unstable == {version:$version, release_url:"https://example.org/beta"}' manifest >/dev/null
"$publisher" "$version" . > log
echo '{"unstable":{"version":"20261214.0-beta.101"}}' > manifest
"$publisher" "$version" . > log
[[ "$(grep -c 'api --method' calls)" == 1 ]]
if grep -Eq 'release (create|upload)' calls; then exit 1; fi
echo 'Beta verification, publication, channel isolation and retry checks passed'
