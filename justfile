# Default recipe (runs when just is called without arguments)
default:
    @just --list

# Read nightly toolchain from rust-toolchain.toml (single source of truth).
nightly_toolchain := `grep '^channel' rust-toolchain.toml | sed 's/.*"\(.*\)"/\1/'`

# Format Rust code
format:
    cargo +{{nightly_toolchain}} fmt --all

# Check if code is formatted
format-check:
    cargo +{{nightly_toolchain}} fmt --all -- --check

# Run the full live provider integration workflow locally (sources .envrc when present).
provider-e2e-weekly:
    ./scripts/run-provider-integration-weekly.sh

# Run only the scenario-driven provider E2E serialization checks.
provider-e2e-scenarios:
    ./scripts/run-provider-e2e-daily.sh

# Compatibility alias for the old daily recipe name.
provider-e2e-daily: provider-e2e-scenarios

# Verify Cargo.lock is in sync with workspace manifests.
lockfile-check:
    cargo fetch --locked

# Lint Rust code using clippy (OS-aware: macOS excludes CUDA features)
lint: lockfile-check
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$(uname -s)" = "Darwin" ]; then
        cargo +{{nightly_toolchain}} clippy -Z unstable-options --workspace --all-targets --exclude moltis-providers --exclude moltis-gateway --exclude moltis-matrix --timings -- -D warnings
        cargo +{{nightly_toolchain}} clippy -Z unstable-options -p moltis-providers --all-targets --features local-llm-metal --timings -- -D warnings
        cargo +{{nightly_toolchain}} clippy -Z unstable-options -p moltis-gateway --all-targets --features local-llm-metal --timings -- -D warnings
    else
        cargo +{{nightly_toolchain}} clippy -Z unstable-options --workspace --all-features --all-targets --timings -- -D warnings
    fi

# Build Tailwind CSS for the web UI.
build-css:
    cd crates/web/ui && ./build.sh

# Build Vite frontend JS (TS/TSX -> dist/).
build-frontend:
    cd crates/web/ui && npm run build

# Build the service worker (sw.ts -> sw.js).
build-sw:
    cd crates/web/ui && npm run build:sw

# Build all web assets (Vite JS + Tailwind CSS + service worker).
build-web-assets:
    ./scripts/build-web-assets.sh

# Ad-hoc codesign debug binaries (macOS only, requires MACOS_CODESIGN_IDENTITY).
# Signs the main binary and all test binaries in target/debug/deps/ so Little
# Snitch doesn't prompt on every rebuild during local dev.
[private]
codesign-debug:
    #!/usr/bin/env bash
    [ "$(uname -s)" = "Darwin" ] || exit 0
    [ -n "${MACOS_CODESIGN_IDENTITY:-}" ] || exit 0
    id="${MACOS_CODESIGN_IDENTIFIER:-org.moltis.dev}"
    sign() { codesign --force --sign "$MACOS_CODESIGN_IDENTITY" --identifier "$id" "$1" 2>/dev/null || true; }
    # Main binary
    if [ -f target/debug/moltis ]; then sign target/debug/moltis; fi
    # Test binaries (Mach-O executables, skip .d/.fingerprint/dylib)
    for bin in target/debug/deps/moltis*; do
        if [ -f "$bin" ] && [ -x "$bin" ] && [[ "$bin" != *.d ]]; then sign "$bin"; fi
    done

# Build the project
build: build-web-assets
    cargo build
    just codesign-debug

# Build in release mode
build-release:
    ./scripts/cargo-build-moltis.sh --release

# Build embedded WASM guest tools and pre-compile to .cwasm for AOT loading.
wasm-tools:
    cargo build --target wasm32-wasip2 -p moltis-wasm-calc -p moltis-wasm-web-fetch -p moltis-wasm-web-search --release
    cargo run -p moltis-wasm-precompile --release

# Build just the release WASM artifacts expected by embedded-wasm builds.
build-wasm-artifacts: wasm-tools
    @echo "Built target/wasm32-wasip2/release/{moltis_wasm_calc,moltis_wasm_web_fetch,moltis_wasm_web_search}.{wasm,cwasm}"

# Build release after ensuring embedded WASM artifacts are present.
build-release-with-wasm: build-wasm-artifacts
    ./scripts/cargo-build-moltis.sh --release

# Run local dev server with workspace-local config/data dirs.
dev-server:
    cargo build --bin moltis
    just codesign-debug
    MOLTIS_SLACK_API_BASE_URL_ALLOWLIST=localhost,127.0.0.1 MOLTIS_CONFIG_DIR=.moltis/config MOLTIS_DATA_DIR=.moltis/ cargo run --bin moltis

# Build Debian package for the current architecture
deb: build-release build-wasm-artifacts
    bash ./scripts/stage-wasm-package-assets.sh target/release
    cargo deb -p moltis --no-build

# Build Debian package for amd64
deb-amd64: build-wasm-artifacts
    ./scripts/cargo-build-moltis.sh --release --target x86_64-unknown-linux-gnu
    bash ./scripts/stage-wasm-package-assets.sh target/x86_64-unknown-linux-gnu/release
    cargo deb -p moltis --no-build --target x86_64-unknown-linux-gnu

# Build Debian package for arm64
deb-arm64: build-wasm-artifacts
    ./scripts/cargo-build-moltis.sh --release --target aarch64-unknown-linux-gnu
    bash ./scripts/stage-wasm-package-assets.sh target/aarch64-unknown-linux-gnu/release
    cargo deb -p moltis --no-build --target aarch64-unknown-linux-gnu

# Build Debian packages for all architectures
deb-all: deb-amd64 deb-arm64

# Build Arch package for the current architecture
arch-pkg: build-release
    #!/usr/bin/env bash
    set -euo pipefail
    VERSION="${MOLTIS_VERSION:-$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)"/\1/')}"
    ARCH=$(uname -m)
    PKG_DIR="target/arch-pkg"
    rm -rf "$PKG_DIR"
    mkdir -p "$PKG_DIR/usr/bin"
    cp target/release/moltis "$PKG_DIR/usr/bin/moltis"
    chmod 755 "$PKG_DIR/usr/bin/moltis"
    cat > "$PKG_DIR/.PKGINFO" <<PKGINFO
    pkgname = moltis
    pkgver = ${VERSION}-1
    pkgdesc = Personal AI gateway inspired by OpenClaw
    url = https://www.moltis.org/
    arch = ${ARCH}
    license = MIT
    PKGINFO
    cd "$PKG_DIR"
    fakeroot -- tar --zstd -cf "../../moltis-${VERSION}-1-${ARCH}.pkg.tar.zst" .PKGINFO usr/
    echo "Built moltis-${VERSION}-1-${ARCH}.pkg.tar.zst"

# Build Arch package for x86_64
arch-pkg-x86_64:
    #!/usr/bin/env bash
    set -euo pipefail
    ./scripts/cargo-build-moltis.sh --release --target x86_64-unknown-linux-gnu
    VERSION="${MOLTIS_VERSION:-$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)"/\1/')}"
    PKG_DIR="target/arch-pkg-x86_64"
    rm -rf "$PKG_DIR"
    mkdir -p "$PKG_DIR/usr/bin"
    cp target/x86_64-unknown-linux-gnu/release/moltis "$PKG_DIR/usr/bin/moltis"
    chmod 755 "$PKG_DIR/usr/bin/moltis"
    cat > "$PKG_DIR/.PKGINFO" <<PKGINFO
    pkgname = moltis
    pkgver = ${VERSION}-1
    pkgdesc = Personal AI gateway inspired by OpenClaw
    url = https://www.moltis.org/
    arch = x86_64
    license = MIT
    PKGINFO
    cd "$PKG_DIR"
    fakeroot -- tar --zstd -cf "../../moltis-${VERSION}-1-x86_64.pkg.tar.zst" .PKGINFO usr/
    echo "Built moltis-${VERSION}-1-x86_64.pkg.tar.zst"

# Build Arch package for aarch64
arch-pkg-aarch64:
    #!/usr/bin/env bash
    set -euo pipefail
    ./scripts/cargo-build-moltis.sh --release --target aarch64-unknown-linux-gnu
    VERSION="${MOLTIS_VERSION:-$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)"/\1/')}"
    PKG_DIR="target/arch-pkg-aarch64"
    rm -rf "$PKG_DIR"
    mkdir -p "$PKG_DIR/usr/bin"
    cp target/aarch64-unknown-linux-gnu/release/moltis "$PKG_DIR/usr/bin/moltis"
    chmod 755 "$PKG_DIR/usr/bin/moltis"
    cat > "$PKG_DIR/.PKGINFO" <<PKGINFO
    pkgname = moltis
    pkgver = ${VERSION}-1
    pkgdesc = Personal AI gateway inspired by OpenClaw
    url = https://www.moltis.org/
    arch = aarch64
    license = MIT
    PKGINFO
    cd "$PKG_DIR"
    fakeroot -- tar --zstd -cf "../../moltis-${VERSION}-1-aarch64.pkg.tar.zst" .PKGINFO usr/
    echo "Built moltis-${VERSION}-1-aarch64.pkg.tar.zst"

# Build Arch packages for all architectures
arch-pkg-all: arch-pkg-x86_64 arch-pkg-aarch64

# Build RPM package for the current architecture
rpm: build-release
    cargo generate-rpm -p crates/cli

# Build RPM package for x86_64
rpm-x86_64:
    ./scripts/cargo-build-moltis.sh --release --target x86_64-unknown-linux-gnu
    cargo generate-rpm -p crates/cli --target x86_64-unknown-linux-gnu

# Build RPM package for aarch64
rpm-aarch64:
    ./scripts/cargo-build-moltis.sh --release --target aarch64-unknown-linux-gnu
    cargo generate-rpm -p crates/cli --target aarch64-unknown-linux-gnu

# Build RPM packages for all architectures
rpm-all: rpm-x86_64 rpm-aarch64

# Build AppImage for the current architecture
appimage: build-release
    #!/usr/bin/env bash
    set -euo pipefail
    VERSION="${MOLTIS_VERSION:-$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)"/\1/')}"
    ARCH=$(uname -m)
    APP_DIR="target/moltis.AppDir"
    rm -rf "$APP_DIR"
    mkdir -p "$APP_DIR/usr/bin"
    cp target/release/moltis "$APP_DIR/usr/bin/moltis"
    chmod 755 "$APP_DIR/usr/bin/moltis"
    cat > "$APP_DIR/moltis.desktop" <<DESKTOP
    [Desktop Entry]
    Type=Application
    Name=Moltis
    Exec=moltis
    Icon=moltis
    Categories=Network;
    Terminal=true
    DESKTOP
    cat > "$APP_DIR/moltis.svg" <<SVG
    <svg xmlns="http://www.w3.org/2000/svg" width="256" height="256"><rect width="256" height="256" fill="#333"/><text x="128" y="140" font-size="120" text-anchor="middle" fill="white">M</text></svg>
    SVG
    ln -sf moltis.svg "$APP_DIR/.DirIcon"
    cat > "$APP_DIR/AppRun" <<'APPRUN'
    #!/bin/sh
    SELF=$(readlink -f "$0")
    HERE=${SELF%/*}
    exec "$HERE/usr/bin/moltis" "$@"
    APPRUN
    chmod +x "$APP_DIR/AppRun"
    if [ ! -f target/appimagetool ]; then
        wget -q "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${ARCH}.AppImage" -O target/appimagetool
        chmod +x target/appimagetool
    fi
    ARCH=${ARCH} target/appimagetool --appimage-extract-and-run "$APP_DIR" "moltis-${VERSION}-${ARCH}.AppImage"
    echo "Built moltis-${VERSION}-${ARCH}.AppImage"

# Build Snap package
snap:
    snapcraft

# Build Flatpak
flatpak:
    cd flatpak && flatpak-builder --repo=repo --force-clean builddir org.moltbot.Moltis.yml

# Run all CI checks (format, lint, build, test)
ci: format-check lint i18n-check build-web-assets build test

# Compile once, then run Rust tests and E2E tests in parallel.
# Uses the same nightly toolchain as clippy/local-validate so the build cache
# is shared — no double-compilation.
build-test: build-web-assets
    #!/usr/bin/env bash
    set -euo pipefail
    echo "==> Building all workspace targets (bins + tests)..."
    if [ "$(uname -s)" = "Darwin" ]; then
        cargo +{{nightly_toolchain}} build --workspace --all-targets
    else
        cargo +{{nightly_toolchain}} build --workspace --all-features --all-targets
    fi
    just codesign-debug
    echo "==> Build complete. Running Rust tests and E2E tests in parallel..."

    RUST_LOG="$(mktemp)"
    E2E_LOG="$(mktemp)"
    trap 'rm -f "${RUST_LOG}" "${E2E_LOG}"' EXIT

    if [ "$(uname -s)" = "Darwin" ]; then
        cargo +{{nightly_toolchain}} nextest run --workspace > "${RUST_LOG}" 2>&1 &
    else
        cargo +{{nightly_toolchain}} nextest run --workspace --all-features > "${RUST_LOG}" 2>&1 &
    fi
    TEST_PID=$!

    (cd crates/web/ui && npm run e2e) > "${E2E_LOG}" 2>&1 &
    E2E_PID=$!

    TEST_EXIT=0; E2E_EXIT=0
    wait "${TEST_PID}" || TEST_EXIT=$?
    wait "${E2E_PID}" || E2E_EXIT=$?

    if [ "${TEST_EXIT}" -ne 0 ]; then
        echo "==> Rust tests FAILED (exit ${TEST_EXIT}):"
        cat "${RUST_LOG}"
    else
        echo "==> Rust tests PASSED"
    fi

    if [ "${E2E_EXIT}" -ne 0 ]; then
        echo "==> E2E tests FAILED (exit ${E2E_EXIT}):"
        cat "${E2E_LOG}"
    else
        echo "==> E2E tests PASSED"
    fi

    exit $(( TEST_EXIT > 0 ? TEST_EXIT : E2E_EXIT ))

# Run the same Rust preflight gates used before release packaging.
release-preflight: lint
    cargo +{{nightly_toolchain}} fmt --all -- --check

# Sync repo-root install.sh into website/install.sh for Cloudflare deployment.
sync-website-install:
    ./scripts/sync-website-install.sh

# Ensure repo-root install.sh and website/install.sh are identical.
check-website-install-sync:
    ./scripts/check-website-install-sync.sh

# Dispatch release workflow from GitHub Actions (normal mode).
release-workflow ref='main':
    gh workflow run release.yml --ref {{ref}} -f dry_run=false

# Dispatch release workflow from GitHub Actions (dry-run mode).
release-workflow-dry ref='main':
    gh workflow run release.yml --ref {{ref}} -f dry_run=true

# Dispatch both release workflow modes for the same ref (dry-run then normal).
release-workflow-both ref='main':
    gh workflow run release.yml --ref {{ref}} -f dry_run=true
    gh workflow run release.yml --ref {{ref}} -f dry_run=false

# Regenerate CHANGELOG.md from git history and tags.
changelog:
    git-cliff --config cliff.toml --output CHANGELOG.md

# Preview unreleased changelog entries from commits since the last tag.
changelog-unreleased:
    git-cliff --config cliff.toml --unreleased

# Generate release entries for unreleased commits under the provided version.
changelog-release version:
    git-cliff --config cliff.toml --unreleased --tag "{{version}}" --strip all

# Commit all changes, push branch, create/update PR, and run local validation.
# All args are optional; defaults are auto-generated from branch + changed files.
ship commit_message='' pr_title='' pr_body='':
    ./scripts/ship-pr.sh {{ quote(commit_message) }} {{ quote(pr_title) }} {{ quote(pr_body) }}

# Run local validation with the full Rust and Playwright test suites.
local-validate-full pr_number='':
    #!/usr/bin/env bash
    set -euo pipefail
    args=()
    if [[ -n {{ quote(pr_number) }} ]]; then
        args+=({{ quote(pr_number) }})
    fi
    # `"${args[@]+...}"` is required: bash 3.2 (the default /bin/bash on macOS)
    # treats a plain `"${args[@]}"` on an empty array as an unbound variable
    # under `set -u`. The array is empty in the supported no-PR local-only mode.
    LOCAL_VALIDATE_TEST_CMD="just test" \
    LOCAL_VALIDATE_E2E_CMD="cd crates/web/ui && npm run e2e:install && npm run e2e" \
        ./scripts/local-validate.sh "${args[@]+"${args[@]}"}"

# Run all tests (nightly to share build cache with clippy/lint, OS-aware).
# On macOS: single nextest run using default features (includes Metal, not CUDA).
# On Linux: --all-features (includes CUDA).
# Builds first so codesign can run before test execution (prevents Little Snitch prompts).
test:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$(uname -s)" = "Darwin" ]; then
        cargo +{{nightly_toolchain}} build --workspace --all-targets
        just codesign-debug
        cargo +{{nightly_toolchain}} nextest run --workspace
    else
        cargo +{{nightly_toolchain}} nextest run --workspace --all-features
    fi

# Run contract test suites (channel, provider, memory, tools)
contract-tests:
    cargo test -p moltis-channels contract
    cargo test -p moltis-providers contract
    cargo test -p moltis-memory contract
    cargo test -p moltis-tools contract

# Verify locale key parity across frontend i18n bundles.
i18n-check:
    ./scripts/i18n-check.sh

# Install browser tooling for gateway web UI e2e tests.
ui-e2e-install:
    cd crates/web/ui && npm install && npm run e2e:install

# Run gateway web UI e2e tests (Playwright).
ui-e2e:
    cargo +{{nightly_toolchain}} build --bin moltis
    just codesign-debug
    cd crates/web/ui && npm run e2e

# Run gateway web UI e2e tests with headed browser.
ui-e2e-headed:
    cargo +{{nightly_toolchain}} build --bin moltis
    just codesign-debug
    cd crates/web/ui && npm run e2e:headed

# Build all Linux packages (deb + rpm + arch + appimage) for all architectures
packages-all: deb-all rpm-all arch-pkg-all

# Try ../moonframe (or MOONFRAME_DIR) without changing tracked pins: run, test or check.
[positional-arguments]
moonframe-local action="run":
    python3 scripts/desktop-moonframe.py local "$1"

# Advance Moonframe and Moonbase together to a published branch or full commit SHA.
[positional-arguments]
moonframe-update ref="main":
    python3 scripts/desktop-moonframe.py update "$1"

# Build the native Moonframe desktop app (All-in-One mode, apps/desktop).
desktop-build: build-web-assets
    MOLTIS_BUILD_FEATURES=portable,embedded-assets ./scripts/cargo-build-moltis.sh --locked
    cd apps/desktop && cargo build --locked
    # A shared target directory already contains both binaries. Otherwise
    # replace the staged daemon atomically so a running service keeps its inode.
    if [ -z "${CARGO_TARGET_DIR:-}" ]; then \
        cp target/debug/moltis apps/desktop/target/debug/moltis.new && \
        mv apps/desktop/target/debug/moltis.new apps/desktop/target/debug/moltis; \
    fi

# Build the lightweight Remote Assistant desktop app (no local daemon).
desktop-remote-build:
    cd apps/desktop && cargo build --no-default-features --features remote

# Run the desktop app's Rust tests (both All-in-One and Remote Assistant).
desktop-test:
    cd apps/desktop && cargo test -p moltis-desktop-cloud -p moltis-desktop-chat
    cd apps/desktop && cargo test --test navigation rich_reply
    cd apps/desktop && cargo test --bin moltis-desktop
    cd apps/desktop && cargo test --no-default-features --features remote --bin moltis-desktop

# Validate all Moonframe Luau mods headlessly in both modes.
desktop-check:
    cd apps/desktop && cargo run -- --check
    cd apps/desktop && MOLTIS_DESKTOP_MODE=remote cargo run -- --check

# Lint the desktop app (All-in-One and Remote Assistant feature combinations).
desktop-lint:
    cd apps/desktop && cargo clippy --workspace --bins --tests -- -D warnings -A deprecated
    cd apps/desktop && cargo clippy --bins --tests --no-default-features --features remote -- -D warnings -A deprecated

# Run the desktop app in All-in-One mode (live-reloads apps/desktop/app/).
desktop-run: desktop-build
    cd apps/desktop && cargo run --locked

# Run the desktop app directly in interactive Demo Mode (no moltis daemon needed).
desktop-demo:
    cd apps/desktop && MOLTIS_DESKTOP_DEMO=1 cargo run

# Run the desktop app in Remote Assistant mode (lightweight remote control).
desktop-remote-run:
    cd apps/desktop && cargo run --no-default-features --features remote

# Package "Moltis.app" (macOS) with the moltis daemon inside.
desktop-package-macos:
    ./scripts/package-desktop-macos.sh

# Package "Moltis Remote.app" (macOS, lightweight Remote Assistant, no daemon).
desktop-package-remote-macos:
    DESKTOP_MODE=remote ./scripts/package-desktop-macos.sh

# Package the Moltis Desktop AppImage (Linux) with the moltis daemon inside.
desktop-package-linux:
    ./scripts/package-desktop-linux.sh

# Package the Moltis Remote AppImage (Linux, lightweight Remote Assistant, no daemon).
desktop-package-remote-linux:
    DESKTOP_MODE=remote ./scripts/package-desktop-linux.sh

# Build "Moltis.app" with the moltis daemon inside (release) and open it.
desktop-open-macos: desktop-package-macos
    open "apps/desktop/target/bundle/Moltis.app"

# Build Rust static library and generated C header for the macOS app.
swift-build-rust:
    ./scripts/build-swift-bridge.sh

# Generate Xcode project from YAML spec in apps/macos.
swift-generate:
    ./scripts/generate-swift-project.sh

# Lint macOS app sources with SwiftLint.
swift-lint:
    ./scripts/lint-swift.sh

# Build Swift macOS app.
swift-build: swift-build-rust swift-generate
    ./scripts/build-swift.sh

# Run Swift app unit tests.
swift-test: swift-build-rust swift-generate
    ./scripts/test-swift.sh

# Build and launch the Swift macOS app locally.
swift-run: swift-build-rust swift-generate
    ./scripts/run-swift.sh

# Open generated project in Xcode.
swift-open: swift-build-rust swift-generate
    open apps/macos/Moltis.xcodeproj

# Generate iOS app Xcode project.
ios-generate:
    ./scripts/generate-ios-project.sh

# Generate Apollo GraphQL types for iOS.
ios-graphql:
    cargo run -p moltis-schema-export -- apps/ios/GraphQL/Schema/schema.graphqls
    ./scripts/generate-ios-graphql.sh

# Build iOS app (generic iOS destination, no signing).
ios-build: ios-generate ios-graphql
    ./scripts/generate-ios-project.sh
    xcodebuild -project apps/ios/Moltis.xcodeproj -scheme Moltis -configuration Debug -destination "generic/platform=iOS" CODE_SIGNING_ALLOWED=NO build

# Lint iOS app sources with SwiftLint.
ios-lint:
    cd apps/ios && swiftlint

# Open iOS project in Xcode (regenerates GraphQL types and project first).
ios-open: ios-generate ios-graphql
    ./scripts/generate-ios-project.sh
    open apps/ios/Moltis.xcodeproj

# Run Python unit tests for the iOS TestFlight and packaging scripts.
ios-tools-test: ios-generate
    PYTHONDONTWRITEBYTECODE=1 python3 apps/ios/tools/test_next_build.py
    PYTHONDONTWRITEBYTECODE=1 python3 apps/ios/tools/test_testflight_notes.py
    PYTHONDONTWRITEBYTECODE=1 python3 apps/ios/tools/test_app_store_connect.py
    PYTHONDONTWRITEBYTECODE=1 python3 apps/ios/tools/test_testflight_distribution.py
    PYTHONDONTWRITEBYTECODE=1 python3 apps/ios/tools/test_signing.py
    PYTHONDONTWRITEBYTECODE=1 python3 apps/ios/tools/test_testflight.py
    PYTHONDONTWRITEBYTECODE=1 python3 apps/ios/tools/test_privacy.py

# Archive Moltis for iOS and upload to TestFlight, sourcing `.envrc.local` if present and taking unset credentials from `pass`.
ios-testflight: ios-generate ios-graphql
    #!/usr/bin/env bash
    set -euo pipefail
    if [ -f .envrc.local ]; then
        set -a
        # shellcheck disable=SC1091
        source .envrc.local
        set +a
    fi
    export APPLE_TEAM_ID="${APPLE_TEAM_ID:-VJAHQVZ96V}"
    export ASC_KEY_ID="${ASC_KEY_ID:-VACF2WK94S}"
    need_p12=0
    if [ -z "${IOS_SIGNING_P12_BASE64:-}" ] && [ -z "${IOS_SIGNING_P12_PATH:-}" ]; then
        if ! security show-keychain-info login.keychain-db >/dev/null 2>&1; then
            need_p12=1
        fi
    fi
    if [ -z "${ASC_ISSUER_ID:-}" ] || [ -z "${ASC_KEY_P8:-}" ] || [ "$need_p12" -eq 1 ]; then
        command -v pass >/dev/null || { echo "Set ASC_ISSUER_ID and ASC_KEY_P8 (and IOS_SIGNING_P12_* if headless), or install pass." >&2; exit 1; }
    fi
    if [ -z "${ASC_ISSUER_ID:-}" ]; then
        raw_issuer=$(pass show apple/app-store-connect-issuer-id)
        ASC_ISSUER_ID=$(printf '%s\n' "$raw_issuer" | grep -oE '[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}' | head -n 1 || true)
        if [ -z "$ASC_ISSUER_ID" ]; then
            ASC_ISSUER_ID=$(printf '%s\n' "$raw_issuer" | head -n 1 | tr -d '[:space:]')
        fi
        export ASC_ISSUER_ID
    fi
    if [ -z "${ASC_KEY_P8:-}" ]; then
        ASC_KEY_P8=$(pass show "herdr-gpui/apple-api-key-$ASC_KEY_ID")
        export ASC_KEY_P8
    fi
    if [ "$need_p12" -eq 1 ]; then
        IOS_SIGNING_P12_BASE64=$(pass show herdr-gpui/ios-ci-development-p12-base64 | tr -d '[:space:]')
        export IOS_SIGNING_P12_BASE64
        if [ -z "${IOS_SIGNING_P12_PASSWORD:-}" ]; then
            IOS_SIGNING_P12_PASSWORD=$(pass show herdr-gpui/ios-ci-development-p12-passphrase | head -n 1)
            export IOS_SIGNING_P12_PASSWORD
        fi
    fi
    echo "Credentials ready (key $ASC_KEY_ID, team $APPLE_TEAM_ID)."
    sh apps/ios/tools/testflight.sh

# Build the APNS push relay.
courier-build:
    cargo build -p moltis-courier --release

# Cross-compile courier for linux/x86_64.
courier-cross:
    cargo build -p moltis-courier --release --target x86_64-unknown-linux-gnu

# Deploy courier to remote server(s) via Ansible.
courier-deploy:
    cd apps/courier/deploy && ansible-playbook playbook.yml

# Run the APNS push relay (dev).
courier-run *ARGS:
    cargo run -p moltis-courier -- {{ARGS}}

# Serve the website locally with SSR partial injection (default 127.0.0.1:4000).
website-dev:
    node website/scripts/build-changelog.mjs
    node website/scripts/dev-server.mjs
