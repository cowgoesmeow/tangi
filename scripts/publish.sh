#!/usr/bin/env bash
# Publish only a released fork version, never a developer's working tree.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(bun -p 'require("./integrations/core/package.json").version')
tag="v$version"
source_repo=cowgoesmeow/privfloe
public_repo=cowgoesmeow/floe-releases
for command in mise xvfb-run curl tar zip unzip zipinfo sha256sum; do
  command -v "$command" >/dev/null || { echo "Missing release prerequisite: $command" >&2; exit 1; }
done

if [[ $(gh release view "$tag" -R "$source_repo" --json isDraft --jq .isDraft) != false ]]; then
  echo "Publish the private $tag release first" >&2
  exit 1
fi
if gh release view "$tag" -R "$public_repo" >/dev/null 2>&1; then
  echo "$public_repo already has $tag; refusing to replace it" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/source"
# GitHub tarballs carry group-write bits absent from a checkout. Archive
# checksums include the mode of copied files such as LICENSE.
gh api "repos/$source_repo/tarball/refs/tags/$tag" | (
  umask 022
  tar -xz --strip-components=1 -C "$work/source"
)
(
  cd "$work/source"
  bun install --frozen-lockfile
  bun run dist:matrix
  bun run verify:compatibility
  bun run verify:release-assets
  smoke="$work/native"
  mkdir "$smoke"
  tar -xzf dist/release/floe-linux-x64.tar.gz -C "$smoke"
  unset FLOE_SMOKE_TASKS_ONLY
  VSIX="$PWD/dist/release/floe-vscode-$version.vsix" FLOE="$smoke/floe" bun run verify:vsix
)

cd "$work/source/dist/release"
bun run "$work/source/scripts/verify-release-assets.ts" .
sha256sum -c SHA256SUMS
gh release create "$tag" -R "$public_repo" --target main --title "Floe $version" \
  --notes "Independent fork of https://github.com/floeorg/floe. Linux x64 and ARM64 (glibc), Windows x64, and the platform-independent Floe VS Code extension. Verify all downloads against SHA256SUMS." \
  floe-linux-x64.tar.gz floe-linux-arm64.tar.gz floe-windows-x64.zip "floe-vscode-$version.vsix" SHA256SUMS
mkdir "$work/download"
gh release download "$tag" -R "$public_repo" -D "$work/download"
cmp SHA256SUMS "$work/download/SHA256SUMS"
bun run "$work/source/scripts/verify-release-assets.ts" "$work/download"
mkdir "$work/public-native"
tar -xzf "$work/download/floe-linux-x64.tar.gz" -C "$work/public-native"
(
  cd "$work/download"
  export MISE_DATA_DIR="$work/mise/data" MISE_CACHE_DIR="$work/mise/cache"
  export MISE_CONFIG_DIR="$work/mise/config" MISE_STATE_DIR="$work/mise/state"
  # A just-published tag can precede the mise version mirror.
  export MISE_USE_VERSIONS_HOST=false
  tool="github:$public_repo@$version"
  mise install "$tool"
  installed=$(mise which --tool "$tool" floe)
  cmp "$work/public-native/floe" "$installed"
  [[ $("$installed" --version) == "floe $version" ]]
  VSIX="$work/download/floe-vscode-$version.vsix" FLOE="$installed" \
    bun run "$work/source/scripts/verify-vsix.ts"
)
