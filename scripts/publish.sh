#!/usr/bin/env bash
# Publish only a released Tangi version, never a developer's working tree.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(bun -p 'require("./integrations/core/package.json").version')
editor_version=$(bun -p 'require("./editors/vscode/package.json").version')
tag="v$version"
repo=cowgoesmeow/tangi
notes=$(realpath "${1:?Pass a Markdown release notes file}")
test -s "$notes"
for command in mise xvfb-run curl tar zip unzip zipinfo sha256sum; do
  command -v "$command" >/dev/null || { echo "Missing release prerequisite: $command" >&2; exit 1; }
done

tag_sha=$(gh api "repos/$repo/git/ref/tags/$tag" --jq .object.sha)
[[ $tag_sha == "$(gh api "repos/$repo/commits/main" --jq .sha)" ]] || { echo 'Tag must point at main' >&2; exit 1; }
if gh release view "$tag" -R "$repo" >/dev/null 2>&1; then
  echo "$repo already has $tag; refusing to replace it" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/source"
# GitHub tarballs carry group-write bits absent from a checkout. Archive
# checksums include the mode of copied files such as LICENSE.
gh api "repos/$repo/tarball/$tag_sha" | (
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
  tar -xzf dist/release/tangi-linux-x64.tar.gz -C "$smoke"
  unset TANGI_SMOKE_TASKS_ONLY
  VSIX="$PWD/dist/release/tangi-vscode-$editor_version.vsix" TANGI="$smoke/tangi" bun run verify:vsix
)

cd "$work/source/dist/release"
bun run "$work/source/scripts/verify-release-assets.ts" .
sha256sum -c SHA256SUMS
[[ $(gh api "repos/$repo/git/ref/tags/$tag" --jq .object.sha) == "$tag_sha" ]]
gh release create "$tag" -R "$repo" --verify-tag --title "Tangi $version" --notes-file "$notes" \
  tangi-linux-x64.tar.gz tangi-linux-arm64.tar.gz tangi-windows-x64.zip "tangi-vscode-$editor_version.vsix" manifest.json SHA256SUMS
mkdir "$work/download"
gh release download "$tag" -R "$repo" -D "$work/download"
cmp SHA256SUMS "$work/download/SHA256SUMS"
bun run "$work/source/scripts/verify-release-assets.ts" "$work/download"
mkdir "$work/public-native"
tar -xzf "$work/download/tangi-linux-x64.tar.gz" -C "$work/public-native"
(
  cd "$work/download"
  export MISE_DATA_DIR="$work/mise/data" MISE_CACHE_DIR="$work/mise/cache"
  export MISE_CONFIG_DIR="$work/mise/config" MISE_STATE_DIR="$work/mise/state"
  # A just-published tag can precede the mise version mirror.
  export MISE_USE_VERSIONS_HOST=false
  tool="github:$repo@$version"
  mise install "$tool"
  installed=$(mise which --tool "$tool" tangi)
  cmp "$work/public-native/tangi" "$installed"
  [[ $("$installed" --version) == "tangi $version" ]]
  VSIX="$work/download/tangi-vscode-$editor_version.vsix" TANGI="$installed" \
    bun run "$work/source/scripts/verify-vsix.ts"
)
