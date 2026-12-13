#!/usr/bin/env bash
# Exercise the real publisher with local files and a fake GitHub API.
set -euo pipefail
publisher="$(cd "$(dirname "$0")" && pwd)/publish-beta.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
export PATH="$work:$PATH" GITHUB_EVENT_NAME=push GITHUB_REF=refs/heads/main
export GITHUB_REPOSITORY=moltis-org/moltis GITHUB_RUN_NUMBER=100
export GITHUB_SHA=0123456789012345678901234567890123456789
version=20261213.0-beta.100

cat > gh <<'MOCK'
#!/usr/bin/env bash
set -euo pipefail
echo "$*" >> calls
case "$1 $2" in
  "api --method")
    [[ "$3 $4" == "PUT repos/$GITHUB_REPOSITORY/contents/website/releases.json" ]]
    [[ "$*" == *"branch=main"* && "$*" == *"sha=original"* ]]
    [[ ! -e conflict ]]
    for arg in "$@"; do
      if [[ "$arg" == content=* ]]; then
        base64 -d <<< "${arg#content=}" > manifest
      fi
    done
    ;;
  "api repos/$GITHUB_REPOSITORY/contents/website/releases.json?ref=main")
    jq -n --arg content "$(base64 -w0 manifest)" '{sha:"original", content:$content}'
    ;;
  "api repos/$GITHUB_REPOSITORY/git/ref/tags/"*)
    echo "${TAG_SHA:-$GITHUB_SHA}"
    ;;
  "release view") cat release ;;
  "release create")
    [[ ! -e release && ! -e fail_upload ]]
    [[ "$*" == *"--target $GITHUB_SHA"* && "$*" == *"--prerelease --latest=false"* ]]
    shift 3
    names=()
    while [[ "$1" != --* ]]; do names+=("$1"); shift; done
    [[ "${#names[@]}" == 51 && "${names[50]}" == SHA256SUMS ]]
    [[ "$(wc -l < SHA256SUMS)" == 10 ]]
    sha256sum --check --strict --quiet SHA256SUMS >&2
    printf '%s\n' "${names[@]}" | jq -Rn --arg sha "$GITHUB_SHA" \
      '{isDraft:false, isPrerelease:true, targetCommitish:$sha, assets:[inputs | {name:.}], url:"https://example.org/beta"}' > release
    ;;
  *) exit 1 ;;
esac
MOCK
chmod +x gh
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
  echo signature > "$file.sig"
  echo certificate > "$file.crt"
done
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
mv "$dmg.sig" saved
reject "$version"
mv saved "$dmg.sig"
echo corruption >> "$dmg"
reject "$version"
echo desktop > "$dmg"
[[ ! -e calls ]]

touch fail_upload
reject "$version"
[[ ! -e release ]]
rm fail_upload
touch conflict
reject "$version"
[[ -s release ]]
rm conflict
TAG_SHA=wrong reject "$version"
jq -e '.unstable.version == "20261212.0-beta.99"' manifest >/dev/null
cp release complete
jq 'del(.assets[0])' complete > release
reject "$version"
jq '.isPrerelease = false' complete > release
reject "$version"
mv complete release
: > calls
"$publisher" "$version" . > log
jq -e --arg version "$version" '.stable == {version:"20261212.01"} and
  .unstable == {version:$version, release_url:"https://example.org/beta"}' manifest >/dev/null
"$publisher" "$version" . > log
echo '{"unstable":{"version":"20261214.0-beta.101"}}' > manifest
"$publisher" "$version" . > log
[[ "$(grep -c 'api --method PUT' calls)" == 1 ]]
if grep -q 'release create' calls; then exit 1; fi
echo 'Beta publication, channel isolation and retry checks passed'
