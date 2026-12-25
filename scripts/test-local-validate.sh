#!/usr/bin/env bash
# Check that local-validate.sh publishes every result, and records a commit as
# validated only then. GitHub, Cargo, and the checks themselves are stand-ins.
set -euo pipefail
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
root="$scratch/checkout"
mkdir -p "$root/scripts" "$root/crates/web/ui/node_modules" "$root/crates/web/src/assets/dist" "$scratch/bin"
cp "$(dirname "$0")/local-validate.sh" "$root/scripts/"

# Reject a status while its context is named in $GH_REJECT: "once" for the first
# request that carries a result, "always" for all of them.
cat > "$scratch/bin/gh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  "repo view"*) echo owner/repo ;;
  *headRefOid*) git rev-parse HEAD ;;
  *baseRefName*) echo main ;;
  *headRepositoryOwner*) echo owner ;;
  *headRepository*) echo repo ;;
  "pr view --json number"*) exit 1 ;;
  *actions/runs*) ;;
  *statuses*)
    state="${4#state=}"
    context="${6#context=}"
    if [[ "$context" == "${GH_REJECT_CONTEXT:-}" && "$state" != pending ]]; then
      if [[ "$GH_REJECT" == always || ! -e "$GH_LOG.rejected" ]]; then
        touch "$GH_LOG.rejected"
        echo "HTTP 502" >&2
        exit 1
      fi
    fi
    echo "$state $context" >>"$GH_LOG" ;;
  *) echo "unexpected gh $*" >&2; exit 1 ;;
esac
SH
chmod +x "$scratch/bin/gh"
for tool in cargo rustup lsof; do
  ln -s "$(type -P true)" "$scratch/bin/$tool"
done

cd "$root"
for script in check-install-package-names check-install-docs check-file-size; do
  printf '#!/usr/bin/env bash\n' > "scripts/$script.sh"
done
chmod +x scripts/*.sh
touch crates/web/src/assets/{style.css,sw.js,dist/main.js} crates/web/ui/node_modules/.keep
echo .local-validate-ok > .gitignore
git init -q -b main
git add -A
git -c user.name=test -c user.email=test@example.com -c commit.gpgsign=false \
  -c core.hooksPath=/dev/null commit -qm fixture

# The checks run in login shells: keep the user's profile from replacing PATH.
export HOME="$scratch" PATH="$scratch/bin:$PATH" GH_TOKEN=test GH_LOG="$scratch/statuses"
export LOCAL_VALIDATE_STATUS_RETRY_DELAY=0 LOCAL_VALIDATE_NIGHTLY_TOOLCHAIN=nightly
for check in FMT BIOME TSC I18N ZIZMOR LINT TEST E2E MACOS_APP IOS_APP BUILD; do
  export "LOCAL_VALIDATE_${check}_CMD=true"
done

fail() {
  echo "FAIL: $1" >&2
  cat "$scratch/output" >&2
  exit 1
}

validate() {
  rm -f "$GH_LOG" "$GH_LOG.rejected"
  touch "$GH_LOG"
  bash scripts/local-validate.sh "$@" >"$scratch/output" 2>&1
}

published() {
  grep -qx "success $1" "$GH_LOG"
}

# A pass without a PR publishes nothing, so it must not stand in for a PR run.
validate || fail "local-only run"
[[ ! -s "$GH_LOG" ]] || fail "local-only run published statuses"
validate 1 || fail "PR run after a local-only run"
published local/e2e || fail "a local-only pass made the PR run skip its statuses"

# A published pass is not repeated.
validate 1 || fail "repeated PR run"
[[ ! -s "$GH_LOG" ]] || fail "a published commit was validated again"

# One rejected request, from an ordinary or a parallel check, loses nothing.
for context in local/lint local/fmt; do
  rm .local-validate-ok
  GH_REJECT=once GH_REJECT_CONTEXT="$context" validate 1 || fail "run with one rejected status"
  published "$context" || fail "$context was not published again"
  published local/e2e || fail "statuses after $context were not published"
done

# A result GitHub never accepts fails the run and leaves the commit unvalidated.
rm .local-validate-ok
if GH_REJECT=always GH_REJECT_CONTEXT=local/lint validate 1; then
  fail "run passed with an unpublished status"
fi
[[ ! -e .local-validate-ok ]] || fail "commit recorded as validated with a status missing"
published local/e2e || fail "one rejected status stopped the others"
validate 1 || fail "run after GitHub recovered"
published local/lint || fail "the next run did not publish the missing status"

echo "local-validate status tests passed"
