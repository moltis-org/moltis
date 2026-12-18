#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
dir=$(mktemp -d "${TMPDIR:-/tmp}/moltis-design.XXXXXXXX")
trap 'rm -rf "$dir"' EXIT
mkdir -p "$dir/app/mods/settings"
cp main.luau style.luau "$dir/app/"
cp -R providers "$dir/app/"
for name in openai anthropic ollama gemini openrouter telegram discord github; do
    cp "../../../../website/images/icons/$name.svg" "$dir/app/mods/settings/"
done
# A Moonframe mod has one compilation unit. Include the documented sample
# without loading a real user's configuration or duplicating the template.
{
    printf 'local template = [====[\n'
    sed -n '/r##"# Moltis User Configuration/,/^"##/{
        /^"##/d
        s/^.*r##"//
        s/{port}/13131/g
        s/{{/{/g
        s/}}/}/g
        p
    }' ../../../../crates/config/src/template.rs
    printf ']====]\n'
    if [[ ${MOONFRAME_DARK_EDITOR:-0} == 1 ]]; then
        echo 'local codeStyle = { background="#151b25", color="#e2e9f4" }'
    else
        echo 'local codeStyle = {}'
    fi
    cat catalog.luau state.luau controls.luau editor.luau pages.luau console.luau window.luau
    if [[ ${1:-} == --test ]]; then cat tests.luau; fi
    printf '\nreturn mod(definition)\n'
} > "$dir/app/mods/settings/main.luau"
if [[ ${1:-} == --export ]]; then
    mkdir -p "$2"
    cp -R "$dir/app/." "$2/"
    exit
fi
if [[ ${1:-} == --test ]]; then shift; set -- --check "$@"; fi
host=${MOONFRAME:-moonframe}
# Use an isolated profile, including the host's saved window and mod state.
XDG_CONFIG_HOME="$dir/config" XDG_DATA_HOME="$dir/data" XDG_STATE_HOME="$dir/state" \
  "$host" "$dir/app" --no-user --release "$@"
