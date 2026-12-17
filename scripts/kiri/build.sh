#!/usr/bin/env bash
# Runs inside the network-isolated Kiri container.
set -euo pipefail
target=$1
version=$2
export CARGO_PROFILE_RELEASE_STRIP=symbols
build=(--release --frozen -p floe --target "$target")
binary=$CARGO_TARGET_DIR/$target/release/floe
case $target in
  x86_64-pc-windows-gnu)
    unset SDKROOT
    export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-Wl,--no-insert-timestamp"
    cargo build "${build[@]}"
    binary+=.exe
    runner=(/usr/lib/wine/wine64)
    WINEPREFIX=$(mktemp -d)
    export WINEPREFIX WINEDEBUG=-all XDG_RUNTIME_DIR="$WINEPREFIX"
    ;;
  aarch64-unknown-linux-gnu)
    unset SDKROOT
    cargo zigbuild "${build[@]}"
    runner=(qemu-aarch64 -L /usr/aarch64-linux-gnu)
    ;;
  aarch64-apple-darwin|x86_64-apple-darwin)
    export MACOSX_DEPLOYMENT_TARGET=11.0
    cargo zigbuild "${build[@]}"
    arch=${target%%-*}
    llvm-objdump-19 --macho --arch="${arch/aarch64/arm64}" --private-headers "$binary" > /tmp/headers
    grep -q 'EXECUTE' /tmp/headers
    if [[ $arch == aarch64 ]]; then grep -q LC_CODE_SIGNATURE /tmp/headers; fi
    grep -aFq "$version" "$binary"
    llvm-objdump-19 --macho --dylibs-used "$binary"
    install -m755 "$binary" /out/floe
    exit 0
    ;;
  *) echo "Unsupported target: $target" >&2; exit 1 ;;
esac

install -m755 "$binary" /out/
cd /tmp
cli=("${runner[@]}" "/out/${binary##*/}")
[[ $("${cli[@]}" --version | tr -d '\r') == "floe $version" ]]
"${cli[@]}" config init --runtime browser
echo 'export const flag: boolean = true' > flag.ts
printf '%s\n' 'import { flag } from "./flag"' \
  'export let result = if flag { 1 } else { 2 }' > main.fl
"${cli[@]}" check main.fl
"${cli[@]}" build main.fl
grep -q 'export const result' .floe/main.ts
