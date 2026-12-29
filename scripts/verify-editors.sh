#!/usr/bin/env bash
# Real Neovim/parser checks; never read or write the user's editor installation.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v nvim >/dev/null
command -v cc >/dev/null
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
export XDG_CONFIG_HOME="$fixture/config" XDG_DATA_HOME="$fixture/data" XDG_STATE_HOME="$fixture/state" XDG_CACHE_HOME="$fixture/cache"
export TANGI_EDITOR_ROOT="$PWD" TANGI_EDITOR_FIXTURE="$fixture"
export TANGI_EDITOR_BINARY="${1:-$PWD/target/ci/tangi}"
parser="$XDG_DATA_HOME/nvim/site/parser/tangi.so"
mkdir -p "$fixture/editors/tree-sitter-tangi" "$XDG_CONFIG_HOME/nvim"
cp -a editors/neovim "$fixture/editors/"
cp -a editors/tree-sitter-tangi/src "$fixture/editors/tree-sitter-tangi/"
nvim --headless -u NONE -i NONE -n -l scripts/verify-editors.lua first
nvim --headless -u NONE -i NONE -n -l scripts/verify-editor-icons.lua
source="$fixture/editors/tree-sitter-tangi/src/parser.c"
cp "$source" "$fixture/current.c"
# An older grammar that does not recognize struct, with the current ABI.
sed 's/"struct"/"strucz"/g' "$source" > "$fixture/stale.c"
cc -shared -fPIC -I editors/tree-sitter-tangi/src -o "$parser" "$fixture/stale.c"
# A successful compilation with an unsupported ABI must preserve the old file.
sed 's/#define LANGUAGE_VERSION 15/#define LANGUAGE_VERSION 999/' "$fixture/current.c" > "$source"
nvim --headless -u NONE -i NONE -n -l scripts/verify-editors.lua rejected
cp "$fixture/current.c" "$source"
nvim --headless -u NONE -i NONE -n -l scripts/verify-editors.lua shadow
nvim --headless -u NONE -i NONE -n -l scripts/verify-editors.lua stale
nvim --headless -u NONE -i NONE -n -l scripts/verify-editors.lua lower-priority
nvim --headless -u NONE -i NONE -n -l scripts/verify-editors.lua current
# Installed parser, but plugin queries only configured in a skipped user config:
# this is unverified, not evidence that the grammar is stale.
printf 'error("user configuration loaded")\n' > "$XDG_CONFIG_HOME/nvim/init.lua"
report=$("$TANGI_EDITOR_BINARY" doctor --editors)
[[ "$report" == *'Loaded parser: unknown'* ]]
[[ "$report" != *'Loaded parser: stale'* ]]
[[ "$report" != *'user configuration loaded'* ]]
echo 'clean doctor probe: OK'
TANGI_PROOF_CLI=$(realpath "$TANGI_EDITOR_BINARY") nvim --headless -u NONE -i NONE -l scripts/verify-editor-commands.lua
TANGI_PROOF_CLI=$(realpath "$TANGI_EDITOR_BINARY") nvim --headless -u NONE -i NONE -l scripts/verify-editor-tasks.lua
nvim --headless -u NONE -i NONE -l editors/neovim/tests/tasks.lua
TANGI_BIN="$TANGI_EDITOR_BINARY" bash scripts/verify-installed-neovim.sh
