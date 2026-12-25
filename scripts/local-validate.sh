#!/usr/bin/env bash

set -euo pipefail

ACTIVE_PIDS=()
CURRENT_PID=""
RUN_CHECK_ASYNC_PID=""
# Results GitHub did not accept, one per line. A file, because the async checks
# publish from subshells.
UNPUBLISHED_STATUSES="$(mktemp -t local-validate-statuses.XXXXXX)"
trap 'rm -f "$UNPUBLISHED_STATUSES"' EXIT

# `"${arr[@]+"${arr[@]}"}"` is required throughout this script: bash 3.2 (the
# default /bin/bash on macOS) treats a plain `"${arr[@]}"` on an empty array as
# an unbound variable under `set -u`. ACTIVE_PIDS is empty before the first
# async check starts and again after the last one is reaped.
remove_active_pid() {
  local target="$1"
  local -a kept=()
  local pid
  for pid in "${ACTIVE_PIDS[@]+"${ACTIVE_PIDS[@]}"}"; do
    if [[ "$pid" != "$target" ]]; then
      kept+=("$pid")
    fi
  done
  if [[ "${#kept[@]}" -gt 0 ]]; then
    ACTIVE_PIDS=("${kept[@]}")
  else
    ACTIVE_PIDS=()
  fi
}

handle_interrupt() {
  echo "Interrupted: stopping local validation..." >&2

  if [[ -n "$CURRENT_PID" ]]; then
    kill -TERM "$CURRENT_PID" 2>/dev/null || true
  fi

  local pid
  for pid in "${ACTIVE_PIDS[@]+"${ACTIVE_PIDS[@]}"}"; do
    kill -TERM "$pid" 2>/dev/null || true
  done

  sleep 1

  if [[ -n "$CURRENT_PID" ]]; then
    kill -KILL "$CURRENT_PID" 2>/dev/null || true
  fi

  for pid in "${ACTIVE_PIDS[@]+"${ACTIVE_PIDS[@]}"}"; do
    kill -KILL "$pid" 2>/dev/null || true
  done

  exit 130
}

trap handle_interrupt INT TERM

# Detect local-only mode: no PR argument and no current PR on this branch.
LOCAL_ONLY=0
PR_NUMBER="${1:-}"

if [[ -z "$PR_NUMBER" ]]; then
  if command -v gh >/dev/null 2>&1 && PR_NUMBER="$(gh pr view --json number -q .number 2>/dev/null)"; then
    : # found a PR for the current branch
  else
    LOCAL_ONLY=1
  fi
fi

if [[ "$LOCAL_ONLY" -eq 0 ]]; then
  if ! command -v gh >/dev/null 2>&1; then
    echo "gh CLI is required for PR mode" >&2
    exit 1
  fi

  if [[ -z "${GH_TOKEN:-}" ]]; then
    if GH_TOKEN="$(gh auth token 2>/dev/null)"; then
      export GH_TOKEN
    else
      echo "GH_TOKEN is required (repo:status or equivalent access)" >&2
      echo "Tip: run 'gh auth login' or export GH_TOKEN with proper scopes." >&2
      exit 1
    fi
  fi

  BASE_REPO="$(gh repo view --json nameWithOwner -q .nameWithOwner)"
  SHA="$(gh pr view "$PR_NUMBER" --repo "$BASE_REPO" --json headRefOid -q .headRefOid)"
  BASE_REF_NAME="$(gh pr view "$PR_NUMBER" --repo "$BASE_REPO" --json baseRefName -q .baseRefName)"
  HEAD_OWNER="$(gh pr view "$PR_NUMBER" --repo "$BASE_REPO" --json headRepositoryOwner -q .headRepositoryOwner.login)"
  HEAD_REPO_NAME="$(gh pr view "$PR_NUMBER" --repo "$BASE_REPO" --json headRepository -q .headRepository.name)"

  if [[ -n "$HEAD_OWNER" && -n "$HEAD_REPO_NAME" ]]; then
    REPO="${HEAD_OWNER}/${HEAD_REPO_NAME}"
  else
    REPO="$BASE_REPO"
  fi

  if [[ "$(git rev-parse HEAD)" != "$SHA" ]]; then
    cat >&2 <<EOF
Current checkout does not match PR head commit.
  local HEAD: $(git rev-parse --short HEAD)
  PR head:    ${SHA:0:7}

Check out the PR head commit before running local validation.
EOF
    exit 1
  fi
else
  SHA="$(git rev-parse HEAD)"
  BASE_REF_NAME="${LOCAL_VALIDATE_BASE_REF:-main}"
fi

# Auto-sync Cargo.lock if stale (common after merging main).
# Uses `cargo fetch` (without --locked) to resolve deps without compiling
# or upgrading existing dependency versions.
if ! cargo fetch --locked 2>/dev/null; then
  echo "Cargo.lock is out of sync — running cargo fetch to update..."
  if cargo fetch 2>/dev/null; then
    if ! git diff --quiet -- Cargo.lock 2>/dev/null; then
      git add Cargo.lock
      git commit -m "chore: sync Cargo.lock"
      SHA="$(git rev-parse HEAD)"
      echo "Auto-committed Cargo.lock sync (new HEAD: ${SHA:0:7})"
      if [[ "$LOCAL_ONLY" -eq 0 ]]; then
        echo "Push this commit so CI sees the updated lockfile."
      fi
    else
      echo "cargo fetch --locked failed but Cargo.lock is unchanged." >&2
      echo "Run 'cargo fetch' manually to diagnose." >&2
      exit 1
    fi
  else
    echo "cargo fetch failed — check your network or Cargo.toml for errors." >&2
    exit 1
  fi
fi

# Reject dirty working trees in PR mode. Validating with uncommitted changes
# publishes statuses for the wrong content. In local-only mode (no PR) we
# allow a dirty tree so developers can lint/test without committing first.
if [[ "$LOCAL_ONLY" -eq 0 ]]; then
  if ! git diff --quiet --ignore-submodules -- || \
     ! git diff --cached --quiet --ignore-submodules -- || \
     [[ -n "$(git ls-files --others --exclude-standard)" ]]; then
    cat >&2 <<EOF
Working tree is not clean.

Commit or stash all local changes (including untracked files) before running
local validation with a PR number.
EOF
    exit 1
  fi
fi

detect_nightly_toolchain() {
  if [[ -n "${LOCAL_VALIDATE_NIGHTLY_TOOLCHAIN:-}" ]]; then
    printf '%s' "$LOCAL_VALIDATE_NIGHTLY_TOOLCHAIN"
    return
  fi

  if [[ -f rust-toolchain.toml ]]; then
    local toml_toolchain
    toml_toolchain="$(sed -nE 's/^channel[[:space:]]*=[[:space:]]*"([^"]+)"/\1/p' rust-toolchain.toml | head -n1)"
    if [[ -n "$toml_toolchain" ]]; then
      printf '%s' "$toml_toolchain"
      return
    fi
  fi

  printf '%s' "nightly"
}

nightly_toolchain="$(detect_nightly_toolchain)"

if [[ -n "${LOCAL_VALIDATE_FMT_CMD:-}" ]]; then
  fmt_cmd="$LOCAL_VALIDATE_FMT_CMD"
elif command -v just >/dev/null 2>&1 && [[ -f justfile ]]; then
  fmt_cmd="just format-check"
else
  fmt_cmd="cargo +${nightly_toolchain} fmt --all -- --check"
fi
biome_cmd="${LOCAL_VALIDATE_BIOME_CMD:-bash -c 'cd crates/web/ui && if [ ! -d node_modules ]; then npm ci; fi && npx biome ci --diagnostic-level=error src/ e2e/'}"
tsc_cmd="${LOCAL_VALIDATE_TSC_CMD:-bash -c 'cd crates/web/ui && if [ ! -d node_modules ]; then npm ci; fi && npx tsc --noEmit'}"
i18n_cmd="${LOCAL_VALIDATE_I18N_CMD:-./scripts/i18n-check.sh}"
zizmor_cmd="${LOCAL_VALIDATE_ZIZMOR_CMD:-./scripts/run-zizmor-resilient.sh . --min-severity high}"
if [[ -n "${LOCAL_VALIDATE_LINT_CMD:-}" ]]; then
  lint_cmd="$LOCAL_VALIDATE_LINT_CMD"
elif command -v just >/dev/null 2>&1 && [[ -f justfile ]]; then
  lint_cmd="just lint"
else
  lint_cmd="cargo +${nightly_toolchain} clippy -Z unstable-options --workspace --all-features --all-targets --timings -- -D warnings"
fi
if [[ -n "${LOCAL_VALIDATE_TEST_CMD:-}" ]]; then
  test_cmd="$LOCAL_VALIDATE_TEST_CMD"
elif command -v just >/dev/null 2>&1 && [[ -f justfile ]]; then
  test_cmd="just test"
else
  test_cmd="cargo +${nightly_toolchain} nextest run --all-features --profile ci"
fi
e2e_cmd="${LOCAL_VALIDATE_E2E_CMD:-cd crates/web/ui && if [ ! -d node_modules ]; then npm ci; fi && npm run e2e:install && npm run e2e}"
ollama_qwen_e2e_cmd="${LOCAL_VALIDATE_OLLAMA_QWEN_E2E_CMD:-cd crates/web/ui && if [ ! -d node_modules ]; then npm ci; fi && npm run e2e:install && MOLTIS_E2E_OLLAMA_QWEN_LIVE=1 npx playwright test --project=ollama-qwen-live e2e/specs/ollama-qwen-live.spec.js}"
coverage_cmd="${LOCAL_VALIDATE_COVERAGE_CMD:-cargo +${nightly_toolchain} llvm-cov --workspace --all-features --html}"
macos_app_cmd="${LOCAL_VALIDATE_MACOS_APP_CMD:-./scripts/build-swift-bridge.sh && ./scripts/generate-swift-project.sh && ./scripts/lint-swift.sh && xcodebuild -project apps/macos/Moltis.xcodeproj -scheme Moltis -configuration Release -destination \"platform=macOS\" -derivedDataPath apps/macos/.derivedData-local-validate CODE_SIGNING_ALLOWED=NO build}"
ios_app_cmd="${LOCAL_VALIDATE_IOS_APP_CMD:-cargo run -p moltis-schema-export -- apps/ios/GraphQL/Schema/schema.graphqls && ./scripts/generate-ios-project.sh && ./scripts/generate-ios-graphql.sh && ./scripts/generate-ios-project.sh && xcodebuild -project apps/ios/Moltis.xcodeproj -scheme Moltis -configuration Debug -destination \"generic/platform=iOS\" CODE_SIGNING_ALLOWED=NO build}"
build_cmd="${LOCAL_VALIDATE_BUILD_CMD:-cargo +${nightly_toolchain} build --workspace --all-features --all-targets}"

strip_all_features_flag() {
  local cmd="$1"
  cmd="${cmd// --all-features / }"
  cmd="${cmd// --all-features/}"
  cmd="${cmd//--all-features /}"
  cmd="${cmd//--all-features/}"
  printf '%s' "$cmd"
}

changed_files() {
  if [[ "$LOCAL_ONLY" -eq 0 ]]; then
    # `gh pr diff` answers HTTP 406 once a PR exceeds 20,000 diff lines, and it
    # exits 0 while printing nothing usable. Left alone that turns the targeted
    # contexts into no-ops that still report "passed", so a large PR would be
    # the least tested one. Fall back to the local range instead.
    local pr_files=""
    if pr_files="$(gh pr diff "$PR_NUMBER" --repo "$BASE_REPO" --name-only 2>/dev/null)" \
      && [[ -n "$pr_files" ]]; then
      printf '%s\n' "$pr_files"
      return
    fi
    echo "[changed-files] gh pr diff unavailable for #${PR_NUMBER}; using the local branch range." >&2
  fi

  local base_ref="${LOCAL_VALIDATE_BASE_REF:-$BASE_REF_NAME}"
  local base_commit=""
  if git rev-parse --verify "origin/${base_ref}" >/dev/null 2>&1; then
    base_commit="$(git merge-base "origin/${base_ref}" HEAD)"
  elif git rev-parse --verify "$base_ref" >/dev/null 2>&1; then
    base_commit="$(git merge-base "$base_ref" HEAD)"
  elif git rev-parse --verify HEAD^ >/dev/null 2>&1; then
    base_commit="HEAD^"
  fi

  if [[ -n "$base_commit" ]]; then
    git diff --name-only "$base_commit"...HEAD
  else
    git diff --name-only HEAD
  fi
}

crate_dir_for_path() {
  local path="$1"
  local dir
  dir="$(dirname "$path")"

  while [[ "$dir" != "." && "$dir" != "/" ]]; do
    if [[ -f "$dir/Cargo.toml" ]]; then
      printf '%s' "$dir"
      return
    fi
    dir="$(dirname "$dir")"
  done
}

package_name_for_path() {
  local dir
  dir="$(crate_dir_for_path "$1")"
  [[ -n "$dir" ]] || return

  sed -nE 's/^name[[:space:]]*=[[:space:]]*"([^"]+)"[[:space:]]*$/\1/p' "$dir/Cargo.toml" \
    | tr -d '\r' \
    | head -n1
}

# Whether a path is a Cargo integration test target (`--test <name>`).
#
# Only `.rs` files directly under a crate's own `tests/` directory are separate
# test binaries. A `tests/` directory nested inside `src/` — e.g.
# `src/session/tests/tests/channel_binding_tests.rs` — is an ordinary inline
# module compiled into the lib, and asking nextest for `--test` on it fails with
# "no test target named ...".
is_integration_test_target() {
  local file="$1"
  local crate_dir
  crate_dir="$(crate_dir_for_path "$file")"
  [[ -n "$crate_dir" ]] || return 1
  [[ "$file" == "$crate_dir"/tests/*.rs ]] || return 1
  # Reject anything deeper than `tests/<name>.rs`.
  local rest="${file#"$crate_dir"/tests/}"
  [[ "$rest" != */* ]]
}

nextest_base_cmd_for_package() {
  local package="$1"
  if [[ "$(uname -s)" == "Darwin" ]]; then
    case "$package" in
      moltis-gateway|moltis-providers)
        printf 'cargo +%s nextest run -p %s --features local-llm-metal' "$nightly_toolchain" "$package"
        ;;
      *)
        printf 'cargo +%s nextest run -p %s' "$nightly_toolchain" "$package"
        ;;
    esac
  else
    printf 'cargo +%s nextest run -p %s --all-features' "$nightly_toolchain" "$package"
  fi
}

build_targeted_rust_test_cmd() {
  local -a commands=()
  local file
  while IFS= read -r file; do
    [[ -e "$file" ]] || continue
    [[ "$file" == *.rs ]] || continue
    # apps/desktop is its own Cargo workspace (excluded from the root one);
    # .github/workflows/desktop.yml tests it.
    [[ "$file" == apps/desktop/* ]] && continue

    local package
    package="$(package_name_for_path "$file")"
    [[ -n "$package" ]] || continue

    local base_cmd
    base_cmd="$(nextest_base_cmd_for_package "$package")"
    if is_integration_test_target "$file"; then
      local test_name
      test_name="$(basename "$file" .rs)"
      commands+=("$base_cmd --test $test_name")
    elif [[ "$file" == */tests/*.rs ]]; then
      # Nested source test modules do not map to Cargo --test targets, and a
      # basename such as `mod` is not a reliable nextest filter.
      commands+=("$base_cmd")
    elif [[ "$(basename "$file")" =~ ^(lib|main|mod)\.rs$ ]] \
      && grep -Eq '#\[(tokio::)?test\]' "$file" 2>/dev/null; then
      # Crate and module roots name their tests after inline modules rather
      # than the source filename, so a filename filter can select zero tests.
      commands+=("$base_cmd")
    elif [[ "$(basename "$file")" == *_tests.rs ]]; then
      # Sibling test files are commonly wired under their production module,
      # e.g. connectors_tests.rs becomes connectors::tests rather than a
      # connectors_tests module.
      local filter_name
      filter_name="$(basename "$file" _tests.rs)"
      commands+=("$base_cmd $filter_name --no-tests=warn")
    elif grep -Eq '#\[(tokio::)?test\]' "$file" 2>/dev/null; then
      # A filename filter is a guess and can select zero tests, e.g. when the
      # file's tests sit behind a feature the targeted run does not enable.
      local filter_name
      filter_name="$(basename "$file" .rs)"
      commands+=("$base_cmd $filter_name --no-tests=warn")
    fi
  done < <(changed_files)

  if [[ "${#commands[@]}" -eq 0 ]]; then
    # Announced here, in the main log: the context's own output is captured and
    # discarded on success, so a skip would otherwise look like a green run.
    echo "[local/test] no changed Rust tests detected; nothing to run." >&2
    printf '%s' 'echo "No changed Rust tests detected; skipping local/test."'
    return
  fi

  local joined="${commands[0]}"
  local command
  for command in "${commands[@]:1}"; do
    joined="$joined && $command"
  done
  printf '%s' "$joined"
}

build_targeted_e2e_cmd() {
  local -a specs=()
  local file
  while IFS= read -r file; do
    [[ -e "$file" ]] || continue
    case "$file" in
      crates/web/ui/e2e/specs/*.js|crates/web/ui/e2e/specs/*.ts)
        specs+=("$file")
        ;;
    esac
  done < <(changed_files)

  if [[ "${#specs[@]}" -eq 0 ]]; then
    echo "[local/e2e] no changed Playwright specs detected; nothing to run." >&2
    printf '%s' 'echo "No changed Playwright specs detected; skipping local/e2e."'
    return
  fi

  printf 'cd crates/web/ui && if [ ! -d node_modules ]; then npm ci; fi && npm run e2e:install && npx playwright test'
  for file in "${specs[@]}"; do
    printf ' %s' "${file#crates/web/ui/}"
  done
}

if [[ "$(uname -s)" == "Darwin" ]] && ! command -v nvcc >/dev/null 2>&1; then
  if [[ -z "${LOCAL_VALIDATE_LINT_CMD:-}" ]]; then
    if command -v just >/dev/null 2>&1 && [[ -f justfile ]]; then
      lint_cmd="just lint"
    else
      lint_cmd="cargo +${nightly_toolchain} clippy -Z unstable-options --workspace --all-targets --exclude moltis-providers --exclude moltis-gateway --timings -- -D warnings && cargo +${nightly_toolchain} clippy -Z unstable-options -p moltis-providers --all-targets --features local-llm-metal --timings -- -D warnings && cargo +${nightly_toolchain} clippy -Z unstable-options -p moltis-gateway --all-targets --features local-llm-metal --timings -- -D warnings"
    fi
  fi
  if [[ -z "${LOCAL_VALIDATE_TEST_CMD:-}" ]]; then
    if command -v just >/dev/null 2>&1 && [[ -f justfile ]]; then
      test_cmd="just test"
    else
      test_cmd="cargo +${nightly_toolchain} nextest run --workspace --all-features --exclude moltis-providers --exclude moltis-gateway && cargo +${nightly_toolchain} nextest run -p moltis-providers --features local-llm-metal && cargo +${nightly_toolchain} nextest run -p moltis-gateway --features local-llm-metal"
    fi
  fi
  if [[ -z "${LOCAL_VALIDATE_BUILD_CMD:-}" ]]; then
    build_cmd="cargo +${nightly_toolchain} build --workspace --all-targets --exclude moltis-providers --exclude moltis-gateway && cargo +${nightly_toolchain} build -p moltis-providers --all-targets --features local-llm-metal && cargo +${nightly_toolchain} build -p moltis-gateway --all-targets --features local-llm-metal"
  fi
  if [[ -z "${LOCAL_VALIDATE_COVERAGE_CMD:-}" ]]; then
    coverage_cmd="cargo +${nightly_toolchain} llvm-cov --workspace --html"
  fi
  build_cmd="$(strip_all_features_flag "$build_cmd")"
  coverage_cmd="$(strip_all_features_flag "$coverage_cmd")"
  echo "Detected macOS without nvcc; using Darwin-native validation commands (metal for provider/gateway, no Linux CUDA path)." >&2
  echo "CI still covers the Linux/CUDA all-features path. Override with LOCAL_VALIDATE_* if you need a different split." >&2
fi

if [[ -z "${LOCAL_VALIDATE_TEST_CMD:-}" ]]; then
  test_cmd="$(build_targeted_rust_test_cmd)"
fi

if [[ -z "${LOCAL_VALIDATE_E2E_CMD:-}" ]]; then
  e2e_cmd="$(build_targeted_e2e_cmd)"
fi

ensure_zizmor() {
  if command -v zizmor >/dev/null 2>&1; then
    return 0
  fi

  case "$(uname -s)" in
    Darwin)
      if command -v brew >/dev/null 2>&1; then
        echo "zizmor not found; installing with Homebrew..." >&2
        brew install zizmor
      fi
      ;;
    Linux)
      if command -v apt-get >/dev/null 2>&1; then
        echo "zizmor not found; installing with apt..." >&2
        sudo apt-get update
        sudo apt-get install -y zizmor
      fi
      ;;
  esac

  if ! command -v zizmor >/dev/null 2>&1; then
    echo "zizmor CLI not found. Install it or set LOCAL_VALIDATE_ZIZMOR_CMD." >&2
    exit 1
  fi
}

if [[ -z "${LOCAL_VALIDATE_ZIZMOR_CMD:-}" ]]; then
  ensure_zizmor
fi

repair_stale_llama_build_dirs() {
  shopt -s nullglob
  for dir in target/*/build/llama-cpp-sys-2-* target/*/build/llama-cpp-2-*; do
    if [[ -d "$dir" ]]; then
      echo "Removing cached llama build dir: $dir"
      rm -rf "$dir"
    fi
  done
  shopt -u nullglob
}

cleanup_e2e_ports() {
  if ! command -v lsof >/dev/null 2>&1; then
    return 0
  fi

  local ports=(
    "${MOLTIS_E2E_PORT:-18789}"
    "${MOLTIS_E2E_ONBOARDING_PORT:-18790}"
    "${MOLTIS_E2E_ONBOARDING_AUTH_PORT:-18791}"
    "${MOLTIS_E2E_OAUTH_PORT:-18792}"
    "${MOLTIS_E2E_ONBOARDING_ANTHROPIC_PORT:-18793}"
    "${MOLTIS_E2E_OPENAI_LIVE_PORT:-18794}"
    "${MOLTIS_E2E_OLLAMA_QWEN_LIVE_PORT:-18795}"
    "${MOLTIS_E2E_OLLAMA_QWEN_API_PORT:-11435}"
  )

  local port
  for port in "${ports[@]}"; do
    local pids
    pids="$(lsof -ti "tcp:${port}" -sTCP:LISTEN 2>/dev/null || true)"
    if [[ -z "$pids" ]]; then
      continue
    fi

    echo "Stopping stale process(es) on TCP ${port}: ${pids//$'\n'/ }"
    while IFS= read -r pid; do
      [[ -n "$pid" ]] && kill -TERM "$pid" 2>/dev/null || true
    done <<<"$pids"

    sleep 1

    local remaining
    remaining="$(lsof -ti "tcp:${port}" -sTCP:LISTEN 2>/dev/null || true)"
    if [[ -n "$remaining" ]]; then
      while IFS= read -r pid; do
        [[ -n "$pid" ]] && kill -KILL "$pid" 2>/dev/null || true
      done <<<"$remaining"
    fi
  done
}

publish_status() {
  gh api "repos/$REPO/statuses/$SHA" \
    -f state="$1" \
    -f context="$2" \
    -f description="$3" \
    -f target_url="https://github.com/$BASE_REPO/pull/$PR_NUMBER" >/dev/null
}

set_status() {
  local state="$1"
  local context="$2"
  local description="$3"

  if [[ "$LOCAL_ONLY" -eq 1 ]]; then
    return 0
  fi

  if publish_status "$state" "$context" "$description"; then
    return 0
  fi

  # One failed request must not stop later statuses. Keep the result to publish
  # at the end; a missed "pending" is replaced by its result anyway.
  echo "Could not publish '$context' ($state)." >&2
  if [[ "$state" != "pending" ]]; then
    printf '%s\t%s\t%s\n' "$state" "$context" "$description" >>"$UNPUBLISHED_STATUSES"
  fi
}

# Publish the results GitHub did not accept the first time. CI waits for every
# one of them, so fail if any is still missing.
publish_remaining_statuses() {
  local state context description
  local attempt
  local missing=0

  while IFS=$'\t' read -r state context description <&3; do
    for attempt in 1 2 3; do
      if publish_status "$state" "$context" "$description"; then
        echo "Published '$context' ($state) after a retry."
        continue 2
      fi
      if [[ "$attempt" -lt 3 ]]; then
        sleep "${LOCAL_VALIDATE_STATUS_RETRY_DELAY:-5}"
      fi
    done
    echo "Failed to publish status '$context' to $REPO@$SHA." >&2
    missing=1
  done 3<"$UNPUBLISHED_STATUSES"

  if [[ "$missing" -eq 0 ]]; then
    return 0
  fi

  cat >&2 <<EOF
The checks passed, but CI is still waiting for the statuses above.
Check that your token can write commit statuses for that repository, then run
this script again.

Expected token access:
- classic PAT: repo:status (or repo)
- fine-grained PAT: Commit statuses (Read and write)

If this is an org with SSO enforcement, authorize the token for the org.
If GH_TOKEN is set in your shell, try unsetting it to use your gh auth token:
  unset GH_TOKEN
EOF
  return 1
}

run_check() {
  local context="$1"
  local cmd="$2"
  local start
  local end
  local duration
  local log_file=""
  local monitor_pid=""

  start="$(date +%s)"
  set_status pending "$context" "Running locally"

  if [[ "$context" == "local/test" && -z "${LOCAL_VALIDATE_TEST_VERBOSE:-}" ]]; then
    log_file="$(mktemp -t local-validate-test.XXXXXX.log)"
    echo "[$context] running with captured output (set LOCAL_VALIDATE_TEST_VERBOSE=1 to stream test logs)."
    bash -lc "$cmd" >"$log_file" 2>&1 &
  else
    bash -lc "$cmd" &
  fi

  CURRENT_PID="$!"
  if [[ -n "$log_file" ]]; then
    (
      local interval
      local now
      local elapsed
      interval="${LOCAL_VALIDATE_PROGRESS_INTERVAL:-30}"
      while kill -0 "$CURRENT_PID" 2>/dev/null; do
        sleep "$interval"
        if kill -0 "$CURRENT_PID" 2>/dev/null; then
          now="$(date +%s)"
          elapsed="$((now - start))"
          echo "[$context] still running (${elapsed}s)."
        fi
      done
    ) &
    monitor_pid="$!"
  fi

  if wait "$CURRENT_PID"; then
    end="$(date +%s)"
    duration="$((end - start))"
    if [[ -n "$monitor_pid" ]]; then
      kill "$monitor_pid" 2>/dev/null || true
      wait "$monitor_pid" 2>/dev/null || true
    fi
    CURRENT_PID=""
    if [[ -n "$log_file" ]]; then
      rm -f "$log_file"
    fi
    set_status success "$context" "Passed locally"
    echo "[$context] passed in ${duration}s"
  else
    end="$(date +%s)"
    duration="$((end - start))"
    if [[ -n "$monitor_pid" ]]; then
      kill "$monitor_pid" 2>/dev/null || true
      wait "$monitor_pid" 2>/dev/null || true
    fi
    CURRENT_PID=""
    if [[ -n "$log_file" ]]; then
      echo "[$context] failed; showing captured output:" >&2
      cat "$log_file" >&2
      rm -f "$log_file"
    fi
    set_status failure "$context" "Failed locally"
    echo "[$context] failed in ${duration}s" >&2
    return 1
  fi
}

run_check_async() {
  local context="$1"
  local cmd="$2"
  local safe_context
  safe_context="${context//\//_}"

  (
    local started
    local ended
    local duration
    started="$(date +%s)"
    if run_check "$context" "$cmd" >&2; then
      ended="$(date +%s)"
      duration="$((ended - started))"
      printf 'ok %s\n' "$duration" >"/tmp/local-validate-${safe_context}.result"
      exit 0
    fi
    ended="$(date +%s)"
    duration="$((ended - started))"
    printf 'fail %s\n' "$duration" >"/tmp/local-validate-${safe_context}.result"
    exit 1
  ) &
  local pid="$!"
  ACTIVE_PIDS+=("$pid")
  RUN_CHECK_ASYNC_PID="$pid"
}

report_async_result() {
  local context="$1"
  local pid="$2"
  local safe_context
  local result_file
  local status_word
  local duration
  safe_context="${context//\//_}"
  result_file="/tmp/local-validate-${safe_context}.result"

  if [[ -f "$result_file" ]]; then
    read -r status_word duration <"$result_file"
    rm -f "$result_file"
    remove_active_pid "$pid"
    echo "[$context] total ${duration}s"
    [[ "$status_word" == "ok" ]]
    return
  fi

  # Rare race fallback: if the child already exited and `wait` has already
  # observed the status, treat missing timing metadata as non-fatal.
  if ! kill -0 "$pid" 2>/dev/null; then
    remove_active_pid "$pid"
    echo "[$context] total unavailable (timing result missing)"
    return 0
  fi

  echo "[$context] missing timing result" >&2
  return 1
}

if [[ "$LOCAL_ONLY" -eq 1 ]]; then
  echo "Local-only validation (${SHA:0:7}) — no statuses will be published"
else
  echo "Validating PR #$PR_NUMBER ($SHA) in $BASE_REPO"
  echo "Publishing commit statuses to: $REPO"

  PR_CHECKS_URL="https://github.com/$BASE_REPO/pull/$PR_NUMBER/checks"
  RUN_URL="$(gh api "repos/$BASE_REPO/actions/runs?head_sha=$SHA&event=pull_request&per_page=1" --jq '.workflow_runs[0].html_url // empty' 2>/dev/null || true)"
  if [[ -n "$RUN_URL" ]]; then
    echo "Current CI workflow: $RUN_URL"
  else
    echo "Current CI checks: $PR_CHECKS_URL"
  fi
fi

# Skip validation if this exact commit already passed. A local-only pass does not
# count for a PR: it published no statuses, and CI waits for them.
VALIDATE_MARKER=".local-validate-ok"
validated="$(cat "$VALIDATE_MARKER" 2>/dev/null || true)"
if [[ "$validated" == "published $SHA" ]] \
  || [[ "$LOCAL_ONLY" -eq 1 && "$validated" == "local $SHA" ]]; then
  echo "Commit ${SHA:0:7} already validated — skipping."
  exit 0
fi

# macOS local builds can leave stale cmake output dirs where configure was skipped
# but no generator files remain. Clean those up before lint/test.
repair_stale_llama_build_dirs

# Biome and tsc run at the same time and each install the web UI's packages when
# they are missing. Install them once first: in a fresh worktree, two `npm ci`
# in one folder break each other.
if [[ -z "${LOCAL_VALIDATE_BIOME_CMD:-}" || -z "${LOCAL_VALIDATE_TSC_CMD:-}" ]] \
  && [[ ! -d crates/web/ui/node_modules ]]; then
  run_check "local/web-deps" "cd crates/web/ui && npm ci"
fi

# Run fast independent checks in parallel.
run_check_async "local/fmt" "$fmt_cmd"
fmt_pid="$RUN_CHECK_ASYNC_PID"
run_check_async "local/biome" "$biome_cmd"
biome_pid="$RUN_CHECK_ASYNC_PID"
run_check_async "local/tsc" "$tsc_cmd"
tsc_pid="$RUN_CHECK_ASYNC_PID"
run_check_async "local/i18n" "$i18n_cmd"
i18n_pid="$RUN_CHECK_ASYNC_PID"
run_check_async "local/zizmor" "$zizmor_cmd"
zizmor_pid="$RUN_CHECK_ASYNC_PID"
run_check_async "local/install-names" "./scripts/check-install-package-names.sh"
install_names_pid="$RUN_CHECK_ASYNC_PID"
run_check_async "local/install-docs" "./scripts/check-install-docs.sh"
install_docs_pid="$RUN_CHECK_ASYNC_PID"
run_check_async "local/file-size" "./scripts/check-file-size.sh"
file_size_pid="$RUN_CHECK_ASYNC_PID"

parallel_failed=0
if ! wait "$fmt_pid"; then parallel_failed=1; fi
if ! report_async_result "local/fmt" "$fmt_pid"; then parallel_failed=1; fi
if ! wait "$biome_pid"; then parallel_failed=1; fi
if ! report_async_result "local/biome" "$biome_pid"; then parallel_failed=1; fi
if ! wait "$tsc_pid"; then parallel_failed=1; fi
if ! report_async_result "local/tsc" "$tsc_pid"; then parallel_failed=1; fi
if ! wait "$i18n_pid"; then parallel_failed=1; fi
if ! report_async_result "local/i18n" "$i18n_pid"; then parallel_failed=1; fi
if ! wait "$install_names_pid"; then parallel_failed=1; fi
if ! report_async_result "local/install-names" "$install_names_pid"; then parallel_failed=1; fi
if ! wait "$install_docs_pid"; then parallel_failed=1; fi
if ! report_async_result "local/install-docs" "$install_docs_pid"; then parallel_failed=1; fi
if ! wait "$file_size_pid"; then parallel_failed=1; fi
if ! report_async_result "local/file-size" "$file_size_pid"; then parallel_failed=1; fi

if [[ "$parallel_failed" -ne 0 ]]; then
  echo "One or more parallel local checks failed." >&2
  exit 1
fi

# Verify Cargo.lock is in sync (same as CI's `cargo fetch --locked`).
run_check "local/lockfile" "cargo fetch --locked"

# Ensure generated web assets exist (not committed; worktrees and fresh clones
# won't have them).
if [[ ! -f crates/web/src/assets/style.css || ! -f crates/web/src/assets/dist/main.js || ! -f crates/web/src/assets/sw.js ]]; then
  echo "Web assets missing — building with just build-web-assets..."
  run_check "local/build-web-assets" "just build-web-assets"
fi

# Lint runs first to warm the cargo build cache (clippy compiles all targets).
# These do not wait on local/zizmor, but local/zizmor remains required.
run_check "local/lint" "$lint_cmd"

# Build and pre-compile WASM guest components if the target is installed.
# Release-profile builds (macOS app, swift-bridge) embed `.cwasm` artifacts
# via include_bytes!.
if rustup target list --installed 2>/dev/null | grep -q wasm32-wasip2; then
  echo "Building WASM tool components..."
  # The precompiler and host resolve guests relative to CARGO_MANIFEST_DIR.
  # Keep the caller's cache for other builds, not these checkout-local artifacts.
  (
    export CARGO_TARGET_DIR="$PWD/target"
    cargo build --target wasm32-wasip2 -p moltis-wasm-calc -p moltis-wasm-web-fetch -p moltis-wasm-web-search --release
    cargo run -p moltis-wasm-precompile --release
  )
fi

# Compile all workspace targets (bin + test harnesses) using the same nightly
# toolchain as clippy. After clippy this is near-instant (shared build cache)
# and means both nextest and E2E reuse these artifacts without recompilation.
run_check "local/build" "$build_cmd"

# Keep test and platform checks sequential to avoid overloading local machines.
run_check "local/test" "$test_cmd"
if [[ "${LOCAL_VALIDATE_SKIP_MACOS_APP:-0}" != "1" ]]; then
  if [[ "$(uname -s)" == "Darwin" ]]; then
    run_check "local/macos-app" "$macos_app_cmd"
  else
    echo "Skipping macOS app checks (requires macOS host)."
    set_status success "local/macos-app" "Skipped on non-macOS host"
  fi
else
  echo "Skipping macOS app checks (LOCAL_VALIDATE_SKIP_MACOS_APP=1)."
  set_status success "local/macos-app" "Skipped via LOCAL_VALIDATE_SKIP_MACOS_APP"
fi

# iOS app validation (macOS hosts only — requires Xcode with iOS SDK).
if [[ "${LOCAL_VALIDATE_SKIP_IOS_APP:-0}" != "1" ]]; then
  if [[ "$(uname -s)" == "Darwin" ]]; then
    run_check "local/ios-app" "$ios_app_cmd"
  else
    echo "Skipping iOS app checks (requires macOS host)."
    set_status success "local/ios-app" "Skipped on non-macOS host"
  fi
else
  echo "Skipping iOS app checks (LOCAL_VALIDATE_SKIP_IOS_APP=1)."
  set_status success "local/ios-app" "Skipped via LOCAL_VALIDATE_SKIP_IOS_APP"
fi

# Gateway web UI e2e tests.
if [[ "${LOCAL_VALIDATE_SKIP_E2E:-0}" != "1" ]]; then
  cleanup_e2e_ports
  run_check "local/e2e" "$e2e_cmd"
else
  echo "Skipping E2E checks (LOCAL_VALIDATE_SKIP_E2E=1)."
fi

if [[ "${LOCAL_VALIDATE_OLLAMA_QWEN_E2E:-0}" == "1" ]]; then
  cleanup_e2e_ports
  run_check "local/e2e-ollama" "$ollama_qwen_e2e_cmd"
else
  echo "Skipping Ollama Qwen live E2E (LOCAL_VALIDATE_OLLAMA_QWEN_E2E=0)."
fi

# Coverage is opt-in because llvm-cov runs the Rust test suite.
if [[ "${LOCAL_VALIDATE_COVERAGE:-0}" == "1" ]] && [[ "${LOCAL_VALIDATE_SKIP_COVERAGE:-0}" != "1" ]] && cargo llvm-cov --version >/dev/null 2>&1; then
  run_check "local/coverage" "$coverage_cmd"
  echo "Coverage report: target/llvm-cov/html/index.html"
elif [[ "${LOCAL_VALIDATE_COVERAGE:-0}" == "1" ]] && [[ "${LOCAL_VALIDATE_SKIP_COVERAGE:-0}" != "1" ]]; then
  echo "Skipping coverage (cargo-llvm-cov not installed). Install with: cargo install cargo-llvm-cov"
else
  echo "Skipping coverage (set LOCAL_VALIDATE_COVERAGE=1 to run)."
fi

# Collect local/zizmor result at the end and fail if it found issues.
zizmor_failed=0
if ! wait "$zizmor_pid"; then
  zizmor_failed=1
fi
if ! report_async_result "local/zizmor" "$zizmor_pid"; then
  zizmor_failed=1
fi
if [[ "$zizmor_failed" -ne 0 ]]; then
  echo "local/zizmor failed." >&2
  exit 1
fi

# Record successful validation for this commit.
if [[ "$LOCAL_ONLY" -eq 1 ]]; then
  printf 'local %s' "$SHA" > "$VALIDATE_MARKER"
  echo "All local checks passed."
else
  publish_remaining_statuses || exit 1
  printf 'published %s' "$SHA" > "$VALIDATE_MARKER"
  echo "All local validation statuses published successfully."
fi
