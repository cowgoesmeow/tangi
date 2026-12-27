#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cli=${FLOE_BIN:-"$repo/target/ci/floe"}
cli=$(realpath "$cli")
profile=$(mktemp -d)
trap 'rm -rf -- "$profile"' EXIT
export XDG_DATA_HOME="$profile/data" XDG_CONFIG_HOME="$profile/config"
export XDG_STATE_HOME="$profile/state" XDG_CACHE_HOME="$profile/cache"
export NVIM_APPNAME=floe-proof
export FLOE_PROOF_CLI="$cli" FLOE_PROOF_ROOT="$profile/project"
mkdir -p "$FLOE_PROOF_ROOT" "$XDG_CONFIG_HOME/$NVIM_APPNAME"
cat > "$XDG_CONFIG_HOME/$NVIM_APPNAME/init.lua" <<'LUA'
vim.g.floe_executable = vim.env.FLOE_PROOF_CLI
if vim.env.FLOE_PROOF_OPTOUT == '1' then vim.g.floe_lsp = false end
vim.cmd('filetype plugin indent on')
LUA
printf '{"type":"module"}\n' > "$FLOE_PROOF_ROOT/package.json"
printf 'export fn helper(value: number): number { value }\n' > "$FLOE_PROOF_ROOT/helper.fl"
cat > "$FLOE_PROOF_ROOT/main.fl" <<'FLOE'
const answer = 42
fn twice(value: number): number { value * 2 }
test "selected" { assert twice(answer) == 84 }
test "selected sibling" { assert true }
FLOE
package="$XDG_DATA_HOME/$NVIM_APPNAME/site/pack/floe/start/floe"
if [[ -n ${FLOE_PREVIOUS_BIN:-} ]]; then
  "$FLOE_PREVIOUS_BIN" install-neovim
  "$FLOE_PREVIOUS_BIN" install-neovim --check
  cp "$package/.floe-managed" "$profile/previous-managed"
fi
"$cli" install-neovim
"$cli" install-neovim --check
test -f "$package/.floe-managed"
# The installed runtime is self-contained: do not add checkout paths to runtimepath.
"$cli" install-neovim
"$cli" install-neovim --check
nvim --headless -i NONE "$FLOE_PROOF_ROOT/main.fl" \
  -c "lua dofile('$repo/scripts/verify-installed-neovim.lua')" -c 'qa!'
FLOE_PROOF_OPTOUT=1 nvim --headless -i NONE "$FLOE_PROOF_ROOT/main.fl" \
  -c "lua dofile('$repo/scripts/verify-installed-neovim.lua')" -c 'qa!'
if [[ -n ${FLOE_PREVIOUS_BIN:-} ]]; then
  if cmp -s "$profile/previous-managed" "$package/.floe-managed"; then
    echo 'previous binary has an identical runtime payload; upgrade/rollback proof needs distinct payloads' >&2
    exit 1
  fi
  "$FLOE_PREVIOUS_BIN" install-neovim
  "$FLOE_PREVIOUS_BIN" install-neovim --check
  cmp "$profile/previous-managed" "$package/.floe-managed"
  "$cli" install-neovim
  "$cli" install-neovim --check
  printf 'Installed Neovim passed: previous payload upgrade, rollback and candidate restoration\n'
fi
"$cli" uninstall-neovim
test ! -e "$package"
if "$cli" install-neovim --check; then
  echo 'removed package unexpectedly passed --check' >&2
  exit 1
fi
printf 'Installed Neovim passed: clean isolated install, reinstall, native startup, opt-out and uninstall\n'
