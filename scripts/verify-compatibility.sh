#!/usr/bin/env bash
# Run after dist:matrix. Test the final archives, not the build directories.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(bun -p 'require("./integrations/core/package.json").version')
root=$PWD
archives=$PWD/dist/release
(cd "$archives" && sha256sum -c SHA256SUMS)
image=$(kiri image inspect floe-cross:gnu --format '{{.Id}}')
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

# Pin the two guest clients independently of the unprivileged, offline runs.
(
  cd "$work"
  base=https://github.com/jdx/mise/releases/download/v2026.12.10/mise-v2026.12.10
  curl -fsSL "$base-linux-arm64-musl.tar.gz" -o arm.tar.gz
  curl -fsSL "$base-windows-x64.zip" -o win.zip
  sha256sum -c <<'SUMS'
1e655f5f145789f076b2865b06b47a8f84db26ecc9449c9b864babf938a1957d  arm.tar.gz
90b88ee8a472536d1c13b41060e951d966923f3cc11490c5a5fa49326aa62e00  win.zip
SUMS
  tar -xzf arm.tar.gz mise/bin/mise
  unzip -q win.zip 'mise/bin/*.exe'
  mkdir previous
  cd previous
  for archive in floe-linux-{x64,arm64}.tar.gz floe-windows-x64.zip; do
    curl -fsSL "https://github.com/cowgoesmeow/floe-releases/releases/download/v0.13.0-privfloe.1/$archive" -o "$archive"
  done
  cat >SHA256SUMS <<'SUMS'
01fb544bfc73fadc323c39c1146acf3827b1b59a1174dabea66649c6099e119f  floe-linux-arm64.tar.gz
df224cee1a66d7448727b9b3d20bf8efabd8bc33bf20842e93a16872d72f6d0b  floe-linux-x64.tar.gz
1fe229481fecc87be1003e2ece2854128c32ef3e73cf211a429c6ffb8c62b983  floe-windows-x64.zip
SUMS
  sha256sum -c SHA256SUMS
)
for platform in linux-x64 linux-arm64 windows-x64; do
  app=$work/$platform
  cp -R tests/compatibility/0.12 "$app"
  echo '{"type":"module"}' > "$app/package.json"
  echo '{"runtime":"browser"}' > "$app/floe.jsonc"
  if [[ $platform == linux-x64 ]]; then
    (cd "$app" && env -i PATH="$PATH" bash "$root/scripts/kiri/qualify.sh" "$platform" "$version" "$archives" "$work/previous")
  else
    kiri run --rm --network none --user "$(id -u):$(id -g)" \
      -v "$work/previous:/previous:ro" \
      -v "$work/mise/bin:/tools:ro" -v "$archives:/archives:ro" -v "$app:/app" -w /app \
      -v "$PWD/scripts/kiri/qualify.sh:/qualify.sh:ro" "$image" bash /qualify.sh "$platform" "$version" /archives /previous
  fi
  node_modules/.bin/tsc --module nodenext --target es2022 --strict --exactOptionalPropertyTypes \
    --noUncheckedIndexedAccess "$app/consumer.mts"
  node "$app/consumer.mjs"
  bun "$app/consumer.mjs"
  echo "PASS: $platform mise installation, compilation, declarations and Node/Bun consumers"
done
