#!/usr/bin/env bash
# Run after dist:verify. The native CLI is the exact binary tested by that gate.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C TZ=UTC
version=$(bun -p 'require("./integrations/core/package.json").version')
toolchain=$(bun -p 'require("./rust-toolchain.toml").toolchain.channel')
cache=$PWD/target/kiri
mkdir -p "$cache" dist
work=$(mktemp -d "$PWD/dist/.matrix-XXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/out" "$work/src" "$work/native"
(cd dist/linux-x64 && sha256sum -c SHA256SUMS)
tar -xzf "dist/linux-x64/cli-$version.tgz" -C "$work/native" --strip-components=1 \
  package/floe package/LICENSE package/THIRD-PARTY-NOTICES
[[ $("$work/native/floe" --version) == "floe $version" ]]

archive() {
  local platform=$1 dir=$2
  if [[ $platform == windows-x64 ]]; then
    (cd "$dir" && touch -t 198001010000 floe.exe LICENSE THIRD-PARTY-NOTICES &&
      zip -Xq "$work/out/floe-$platform.zip" floe.exe LICENSE THIRD-PARTY-NOTICES)
    unzip -tq "$work/out/floe-$platform.zip"
  else
    tar -C "$dir" --mtime=@0 --owner=0 --group=0 --numeric-owner -czf \
      "$work/out/floe-$platform.tar.gz" floe LICENSE THIRD-PARTY-NOTICES
    tar -tzf "$work/out/floe-$platform.tar.gz" >/dev/null
  fi
}
archive linux-x64 "$work/native"

# Only the toolchain bootstrap has network access. Don't mount host credentials,
# the JJ workspace, or the user's Cargo home into the builder.
kiri build -t floe-cross:gnu scripts/kiri
image=$(kiri image inspect floe-cross:gnu --format '{{.Id}}')
container=(kiri run --rm --user "$(id -u):$(id -g)" -v "$cache:/cache"
  -e HOME=/cache -e RUSTUP_HOME=/cache/rustup -e CARGO_HOME=/cache/cargo
  -e RUSTUP_TOOLCHAIN="$toolchain" -e CARGO_TARGET_DIR=/cache/build)
platforms=(windows-x64 linux-arm64)
targets=(x86_64-pc-windows-gnu aarch64-unknown-linux-gnu)
"${container[@]}" "$image" rustup toolchain install "$toolchain" --no-self-update --profile minimal \
  --target "$(IFS=,; echo "${targets[*]}")"
cp -a Cargo.toml Cargo.lock crates "$work/src/"
cp -a --parents integrations/*/src/index.ts editors/neovim/{lua,plugin,ftdetect,queries} \
  editors/tree-sitter-floe/src "$work/src/"
mkdir "$work/src/.cargo"
if ! (cd "$work/src" && cargo vendor --locked vendor >.cargo/config.toml 2>"$work/vendor.log"); then
  cat "$work/vendor.log" >&2
  exit 1
fi
for i in "${!targets[@]}"; do
  platform=${platforms[i]}
  target=${targets[i]}
  echo "Building $platform ($target)"
  dir=$work/$platform
  mkdir "$dir"
  "${container[@]}" --network none -v "$work/src:/src:ro" -w /src -v "$dir:/out" \
    -v "$PWD/scripts/kiri/build.sh:/build.sh:ro" "$image" bash /build.sh "$target" "$version"
  cp LICENSE "$dir/"
  bun -e 'import { notices } from "./scripts/notices"; process.stdout.write(notices(Bun.argv[1]))' \
    "$target" >"$dir/THIRD-PARTY-NOTICES"
  archive "$platform" "$dir"
done
bun run scripts/pack-vsix.ts "$work/out/$(bun -p '`floe-vscode-${require("./integrations/core/package.json").version}.vsix`')"
(cd "$work/out" && sha256sum floe-* > SHA256SUMS && sha256sum -c SHA256SUMS)
mkdir -p dist/release
rm -f dist/release/floe-darwin-{arm64,x64}.tar.gz
mv "$work/out"/floe-* dist/release/
mv "$work/out/SHA256SUMS" dist/release/
bun run scripts/verify-release-assets.ts dist/release
