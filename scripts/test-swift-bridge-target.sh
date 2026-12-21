#!/usr/bin/env bash
# Reproduce a worktree inheriting CARGO_TARGET_DIR without requiring Xcode.
set -euo pipefail
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
root="$scratch/desktop checkout"
mkdir -p "$root/scripts" "$scratch/bin"
cp "$(dirname "$0")/build-swift-bridge.sh" "$root/scripts/"

# Only the bridge build produces a library. Record where every Cargo invocation
# wrote, including the guest build and precompiler, before the real copy step.
cat > "$scratch/bin/rustup" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
case "$1" in
  target) exit 0 ;;
  show) echo test-toolchain ;;
  run)
    [[ "$3" == cargo ]]
    printf '%s\n' "$CARGO_TARGET_DIR" >> "$PWD/targets"
    if [[ "$*" == *'build -p moltis-swift-bridge '* ]]; then
      lib="$CARGO_TARGET_DIR/aarch64-apple-darwin/release"
      mkdir -p "$lib"
      echo fixture > "$lib/libmoltis_swift_bridge.a"
    fi ;;
  *) exit 1 ;;
esac
SH
chmod +x "$scratch/bin/rustup"
ln -s /usr/bin/true "$scratch/bin/cbindgen"
ln -s /usr/bin/false "$scratch/bin/lipo"
cd "$root"
PATH="$scratch/bin:$PATH" CARGO_TARGET_DIR="$scratch/shared" \
  MOLTIS_SWIFT_BRIDGE_TARGETS=aarch64-apple-darwin MOLTIS_SWIFT_BRIDGE_PROFILE=release \
  MOLTIS_SWIFT_BRIDGE_SKIP_WASM_BUILD=0 MOLTIS_SWIFT_BRIDGE_SKIP_WASM_PRECOMPILE=0 \
  bash scripts/build-swift-bridge.sh
printf '%s\n' "$PWD/target" "$PWD/target" "$PWD/target" | diff -u - targets
grep -qx fixture apps/macos/Generated/libmoltis_bridge.a
[[ ! -e "$scratch/shared" ]]
