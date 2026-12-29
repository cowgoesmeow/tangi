#!/usr/bin/env bash
# Run after bun run build. Reuse the image and rustup targets from dist:matrix.
# KIRI_CACHE may point at another Tangi checkout's target/kiri directory.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(realpath ../../..)
cache=${KIRI_CACHE:-$root/target/kiri}
sdk=$(realpath "${XWIN_SDK:?Set XWIN_SDK to an xwin splat directory}")
toolchain=$(bun -p 'require(process.argv[1]).toolchain.channel' "$root/rust-toolchain.toml")
image=$(kiri image inspect tangi-cross:gnu --format '{{.Id}}')
test -d "$cache/rustup/toolchains/$toolchain-x86_64-unknown-linux-gnu/lib/rustlib/x86_64-pc-windows-msvc"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/src/.cargo" "$work/guest/dist/native"
cp -r rust/{Cargo.toml,Cargo.lock,src,build.rs} "$work/src/"
bun pm pack --destination "$work"
tar -xzf "$work"/*.tgz --strip-components=1 -C "$work/guest" --exclude='*.node'
cp scripts/probe.mjs "$work/guest/"
(cd "$work/src" && cargo vendor --locked vendor > .cargo/config.toml)

# Extract only the runtime executables; never run third-party install scripts.
cd "$work/guest"
for spec in node-linux-arm64@22.23.5 node-win-x64@22.23.5 @oven/bun-linux-aarch64@1.5.0 @oven/bun-windows-x64@1.5.0; do
  archive=$(npm pack --silent --ignore-scripts "$spec")
  binary=$(tar -tzf "$archive" | grep -E '/(node|bun)(\.exe)?$')
  tar -xzf "$archive" --strip-components="$(awk -F/ '{print NF-1}' <<< "$binary")" "$binary"
  rm "$archive"
done
kiri run --rm -i --network none --user "$(id -u):$(id -g)" \
  -v "$cache/rustup:/rustup:ro" -e RUSTUP_HOME=/rustup -e RUSTUP_TOOLCHAIN="$toolchain" \
  -v "$sdk:/xwin:ro" \
  -v "$work/src:/src:ro" -v "$work/guest:/guest:ro" -w /src "$image" bash -seu <<'GUEST'
export HOME=$(mktemp -d)
export CARGO_HOME=$HOME/cargo CARGO_TARGET_DIR=$HOME/target
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
arm=aarch64-unknown-linux-gnu
win=x86_64-pc-windows-msvc
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=rust-lld
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-Lnative=/xwin/crt/lib/x86_64 -Lnative=/xwin/sdk/lib/um/x86_64 -Lnative=/xwin/sdk/lib/ucrt/x86_64"
cargo build --quiet --frozen --release --target "$arm" --target "$win"
cp -r /guest "$HOME/probe"
cd "$HOME/probe"
cp "$CARGO_TARGET_DIR/$arm/release/libtangi_napi_probe.so" dist/native/probe.linux-arm64-gnu.node
cp "$CARGO_TARGET_DIR/$win/release/tangi_napi_probe.dll" dist/native/probe.win32-x64-msvc.node
for runtime in node bun; do
  timeout 30 qemu-aarch64 -L /usr/aarch64-linux-gnu "./$runtime" probe.mjs
done
export WINEPREFIX=$HOME/wine WINEDEBUG=-all XDG_RUNTIME_DIR=$HOME
for runtime in node bun; do
  timeout 30 /usr/lib/wine/wine64 "./$runtime.exe" probe.mjs > log 2>&1 || { cat log; exit 1; }
  cat log
done
GUEST
