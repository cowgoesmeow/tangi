#!/usr/bin/env bash
# Run after dist:matrix. Test the final archives, not the build directories.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(bun -p 'require("./integrations/core/package.json").version')
previous=0.51.0
if [[ $previous == "$version" ]]; then
  echo 'The control and candidate need distinct mise versions' >&2
  exit 1
fi
root=$PWD
archives=$PWD/dist/release
(cd "$archives" && sha256sum -c SHA256SUMS)
image=$(kiri image inspect tangi-cross:gnu --format '{{.Id}}')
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
  for archive in tangi-linux-{x64,arm64}.tar.gz tangi-windows-x64.zip; do
    curl -fsSL "https://github.com/cowgoesmeow/tangi/releases/download/v$previous/$archive" -o "$archive"
  done
  cat > SHA256SUMS <<'SUMS'
09c22eb255ad8dd6e83b8dc1f530e8e7b9e7e75bdcfdcb9e7e374122c994d4c3  tangi-linux-arm64.tar.gz
e85adfb29ad22558699e5b375f73d0edb64a9000b9f5abb8d409d1ed9953d9d4  tangi-linux-x64.tar.gz
b23697f5920ecdc90c92545c4b8a356438c24dbaafc99464be4d68749a3ddf7e  tangi-windows-x64.zip
SUMS
  sha256sum -c SHA256SUMS
)
for platform in linux-x64 linux-arm64 windows-x64; do
  app=$work/$platform
  cp -R tests/compatibility/0.36 "$app"
  cp -R tests/compatibility/0.12/src "$app/legacy"
  echo '{"type":"module","exports":{".":{"types":"./dist/index.d.ts","import":"./dist/index.js"}}}' > "$app/package.json"
  echo '{"runtime":"browser"}' > "$app/tangi.jsonc"
  if [[ $platform == linux-x64 ]]; then
    (cd "$app" && env -i PATH="$PATH" bash "$root/scripts/kiri/qualify.sh" "$platform" "$version" "$archives" "$work/previous" "$previous")
  else
    kiri run --rm --network none --user "$(id -u):$(id -g)" \
      -v "$work/previous:/previous:ro" \
      -v "$work/mise/bin:/tools:ro" -v "$archives:/archives:ro" -v "$app:/app" -w /app \
      -v "$PWD/scripts/kiri/qualify.sh:/qualify.sh:ro" "$image" bash /qualify.sh "$platform" "$version" /archives /previous "$previous"
  fi
  api_cli=$(cd "$work/linux-x64/home" && env -i PATH="$PATH" HOME="$PWD" mise which --tool "http:tangi@$version" tangi)
  [[ $("$api_cli" --version) == "tangi $version" ]]
  for stage in install upgrade rollback; do
    cp "$app/consumer.mts" "$app/$stage/"
    cp "$app/package.json" "$app/$stage/"
    ln -s "$root/node_modules" "$app/$stage/node_modules"
    (cd "$app/$stage" && "$api_cli" api check "$app/api.json")
    node_modules/.bin/tsc --module nodenext --target es2022 --strict --exactOptionalPropertyTypes \
      --noUncheckedIndexedAccess "$app/$stage/consumer.mts"
    node "$app/$stage/consumer.mjs"
    bun "$app/$stage/consumer.mjs"
    echo "PASS: $platform $stage declarations and Node/Bun consumers"
  done
done

# Exercise both installed pins without reading the user's mise state.
env -i PATH="$PATH" HOME="$work/linux-x64/home" bash scripts/verify-deployment.sh "$previous" "$version"
