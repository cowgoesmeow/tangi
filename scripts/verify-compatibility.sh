#!/usr/bin/env bash
# Run after dist:matrix. Test the final archives, not the build directories.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(bun -p 'require("./integrations/core/package.json").version')
previous=0.34.0-privfloe.1
if [[ $previous == "$version" ]]; then
  echo 'The control and candidate need distinct mise versions' >&2
  exit 1
fi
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
  # The host and offline guests must agree on the version behind these hashes.
  mkdir previous
  cd previous
  for archive in floe-linux-{x64,arm64}.tar.gz floe-windows-x64.zip; do
    curl -fsSL "https://github.com/cowgoesmeow/floe-releases/releases/download/v$previous/$archive" -o "$archive"
  done
  cat >SHA256SUMS <<'SUMS'
9f2129ab4b37b3fecf484f92e3de83616e56b4d101df042ddf0dc6378d1bf454  floe-linux-arm64.tar.gz
f09ecdef44718c3a2e631bd8fabfd2e9f198ea9b39b9a05496ac22f870987362  floe-linux-x64.tar.gz
68ae8c6709cf352500a92ae83d2cdb10536a466aec994f41606527869603fe04  floe-windows-x64.zip
SUMS
  sha256sum -c SHA256SUMS
)
for platform in linux-x64 linux-arm64 windows-x64; do
  app=$work/$platform
  cp -R tests/compatibility/0.12 "$app"
  echo '{"type":"module"}' > "$app/package.json"
  echo '{"runtime":"browser"}' > "$app/floe.jsonc"
  if [[ $platform == linux-x64 ]]; then
    (cd "$app" && env -i PATH="$PATH" bash "$root/scripts/kiri/qualify.sh" "$platform" "$version" "$archives" "$work/previous" "$previous")
  else
    kiri run --rm --network none --user "$(id -u):$(id -g)" \
      -v "$work/previous:/previous:ro" \
      -v "$work/mise/bin:/tools:ro" -v "$archives:/archives:ro" -v "$app:/app" -w /app \
      -v "$PWD/scripts/kiri/qualify.sh:/qualify.sh:ro" "$image" bash /qualify.sh "$platform" "$version" /archives /previous "$previous"
  fi
  for stage in install upgrade rollback; do
    cp "$app/consumer.mts" "$app/$stage/"
    node_modules/.bin/tsc --module nodenext --target es2022 --strict --exactOptionalPropertyTypes \
      --noUncheckedIndexedAccess "$app/$stage/consumer.mts"
    node "$app/$stage/consumer.mjs"
    bun "$app/$stage/consumer.mjs"
    echo "PASS: $platform $stage declarations and Node/Bun consumers"
  done
done

# Exercise both installed pins without reading the user's mise state.
env -i PATH="$PATH" HOME="$work/linux-x64/home" bash scripts/verify-deployment.sh "$previous" "$version"
