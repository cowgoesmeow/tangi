#!/usr/bin/env bash
# Publish only a released fork version, never a developer's working tree.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(bun -p 'require("./integrations/core/package.json").version')
tag="v$version"
source_repo=cowgoesmeow/privfloe
public_repo=cowgoesmeow/floe-releases
archive=floe-linux-x64.tar.gz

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
mkdir "$work/source" "$work/public"
gh api "repos/$source_repo/tarball/refs/tags/$tag" | tar -xz --strip-components=1 -C "$work/source"
(
  cd "$work/source"
  export RUSTFLAGS="--remap-path-prefix=$HOME=/build/home --remap-path-prefix=$work=/build/floe"
  bun install --frozen-lockfile
  bun run dist:verify
  cd dist/linux-x64
  sha256sum -c SHA256SUMS
  tar -xzf "cli-$version.tgz" -C "$work/public" --strip-components=1 \
    package/floe package/LICENSE package/THIRD-PARTY-NOTICES
)

cd "$work/public"
[[ $(./floe --version) == "floe $version" ]]
tar --mtime=@0 --owner=0 --group=0 --numeric-owner -czf "$archive" floe LICENSE THIRD-PARTY-NOTICES
sha256sum "$archive" > SHA256SUMS
gh release create "$tag" -R "$public_repo" --target main --title "Floe $version" \
  --notes "Independent fork of https://github.com/floeorg/floe for Linux x86-64 (glibc). Download $archive and SHA256SUMS. See the repository README for mise installation." \
  "$archive" SHA256SUMS
