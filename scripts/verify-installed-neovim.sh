#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cli=${TANGI_BIN:-"$repo/target/ci/tangi"}
cli=$(realpath "$cli")
profile=$(mktemp -d)
trap 'rm -rf -- "$profile"' EXIT
export XDG_DATA_HOME="$profile/data" XDG_CONFIG_HOME="$profile/config"
export XDG_STATE_HOME="$profile/state" XDG_CACHE_HOME="$profile/cache"
export NVIM_APPNAME=tangi-proof
export TANGI_PROOF_CLI="$cli" TANGI_PROOF_ROOT="$profile/project"
mkdir -p "$TANGI_PROOF_ROOT" "$XDG_CONFIG_HOME/$NVIM_APPNAME"
cat > "$XDG_CONFIG_HOME/$NVIM_APPNAME/init.lua" <<'LUA'
vim.g.tangi_executable = vim.env.TANGI_PROOF_CLI
if vim.env.TANGI_PROOF_OPTOUT == '1' then vim.g.tangi_lsp = false end
vim.cmd('filetype plugin indent on')
LUA
printf '{"type":"module"}\n' > "$TANGI_PROOF_ROOT/package.json"
printf 'export fn helper(value: number): number { value }\n' > "$TANGI_PROOF_ROOT/helper.tg"
cat > "$TANGI_PROOF_ROOT/main.tg" <<'TANGI'
const answer = 42
fn twice(value: number): number { value * 2 }
test "selected" { assert twice(answer) == 84 }
test "selected sibling" { assert true }
TANGI
package="$XDG_DATA_HOME/$NVIM_APPNAME/site/pack/tangi/start/tangi"
previous_package=$package
previous_manifest=.tangi-managed
if [[ -n ${TANGI_PREVIOUS_BIN:-} ]]; then
  "$TANGI_PREVIOUS_BIN" install-neovim
  "$TANGI_PREVIOUS_BIN" install-neovim --check
  if [[ $("$TANGI_PREVIOUS_BIN" --version) == "floe "* ]]; then
    previous_package="$XDG_DATA_HOME/$NVIM_APPNAME/site/pack/floe/start/floe"
    previous_manifest=.floe-managed
  fi
  cp "$previous_package/$previous_manifest" "$profile/previous-managed"
  if [[ $previous_package != "$package" ]]; then
    # A Floe rollback needs its own plugin, source suffix and LSP.
    mkdir "$profile/legacy"
    cp "$TANGI_PROOF_ROOT/package.json" "$profile/legacy/"
    for stem in main helper; do
      cp "$TANGI_PROOF_ROOT/$stem.tg" "$profile/legacy/$stem.fl"
    done
    sed -e 's/tangi/floe/g; s/Tangi/Floe/g; s/\.tg/.fl/g' \
      "$repo/scripts/verify-installed-neovim.lua" > "$profile/legacy.lua"
    legacy_cli="$TANGI_PREVIOUS_BIN"
    unset TANGI_PREVIOUS_BIN
    "$legacy_cli" uninstall-neovim
    test ! -e "$previous_package"
  fi
fi
"$cli" install-neovim
"$cli" install-neovim --check
test -f "$package/.tangi-managed"
# The installed runtime is self-contained: do not add checkout paths to runtimepath.
"$cli" install-neovim
"$cli" install-neovim --check
nvim --headless -i NONE "$TANGI_PROOF_ROOT/main.tg" \
  -c "lua dofile('$repo/scripts/verify-installed-neovim.lua')" -c 'qa!'
TANGI_PROOF_OPTOUT=1 nvim --headless -i NONE "$TANGI_PROOF_ROOT/main.tg" \
  -c "lua dofile('$repo/scripts/verify-installed-neovim.lua')" -c 'qa!'
if [[ -n ${legacy_cli:-} ]]; then export TANGI_PREVIOUS_BIN="$legacy_cli"; fi
if [[ -n ${TANGI_PREVIOUS_BIN:-} ]]; then
  if cmp -s "$profile/previous-managed" "$package/.tangi-managed"; then
    echo 'previous binary has an identical runtime payload; upgrade/rollback proof needs distinct payloads' >&2
    exit 1
  fi
  if [[ $previous_package != "$package" ]]; then "$cli" uninstall-neovim; fi
  "$TANGI_PREVIOUS_BIN" install-neovim
  "$TANGI_PREVIOUS_BIN" install-neovim --check
  cmp "$profile/previous-managed" "$previous_package/$previous_manifest"
  if [[ $previous_package != "$package" ]]; then
    TANGI_PROOF_ROOT="$profile/legacy" TANGI_PROOF_CLI="$legacy_cli" \
      env -u TANGI_PREVIOUS_BIN nvim --headless -i NONE "$profile/legacy/main.fl" \
      --cmd 'let g:floe_executable = $TANGI_PROOF_CLI' \
      -c "lua dofile('$profile/legacy.lua')" -c 'qa!'
    "$TANGI_PREVIOUS_BIN" uninstall-neovim
  fi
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
