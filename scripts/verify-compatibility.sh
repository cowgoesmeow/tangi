#!/usr/bin/env bash
# Run after dist:matrix. Test the final archives, not the build directories.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(bun -p 'require("./integrations/core/package.json").version')
previous=0.23.0-privfloe.1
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
2044b4171deda46491aa37f38e380267e9269fdd801a4ce03b1e4a781b327db6  floe-linux-arm64.tar.gz
94f0a9926694e5c6232015c96b158c625ed84c911a3c130b6a61ef4995734814  floe-linux-x64.tar.gz
04cb66b27891bc0760ae72643f535c376cfb03e065780f67fa5fb8bef7ca23bc  floe-windows-x64.zip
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
2044b4171deda46491aa37f38e380267e9269fdd801a4ce03b1e4a781b327db6  floe-linux-arm64.tar.gz
94f0a9926694e5c6232015c96b158c625ed84c911a3c130b6a61ef4995734814  floe-linux-x64.tar.gz
04cb66b27891bc0760ae72643f535c376cfb03e065780f67fa5fb8bef7ca23bc  floe-windows-x64.zip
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
