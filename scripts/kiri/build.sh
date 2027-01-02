#!/usr/bin/env bash
# Runs inside the network-isolated Kiri container.
set -euo pipefail
target=$1
version=$2
export CARGO_PROFILE_RELEASE_STRIP=symbols
build=(--release --frozen -p tangi --target "$target")
binary=$CARGO_TARGET_DIR/$target/release/tangi
case $target in
  x86_64-pc-windows-gnu)
    export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-Wl,--no-insert-timestamp"
    binary+=.exe
    runner=(/usr/lib/wine/wine64)
    WINEPREFIX=$(mktemp -d)
    export WINEPREFIX WINEDEBUG=-all XDG_RUNTIME_DIR="$WINEPREFIX"
    ;;
  aarch64-unknown-linux-gnu)
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
    runner=(qemu-aarch64 -L /usr/aarch64-linux-gnu)
    ;;
  *) echo "Unsupported target: $target" >&2; exit 1 ;;
esac
cargo build "${build[@]}"

install -m755 "$binary" /out/
cd /tmp
cli=("${runner[@]}" "/out/${binary##*/}")
[[ $("${cli[@]}" --version | tr -d '\r') == "tangi $version" ]]
"${cli[@]}" docs Promise.retry --limit 2 > /tmp/retry.txt
grep -Fq 'Promise.retry(read, 2)' /tmp/retry.txt
export NVIM_APPNAME=tangi-guest
"${cli[@]}" install-neovim
"${cli[@]}" install-neovim --check
"${cli[@]}" uninstall-neovim
"${cli[@]}" config init --runtime browser
echo 'export const flag: boolean = true' > flag.ts
printf '%s\n' 'import { flag } from "./flag"' \
  'export const result = if flag { 1 } else { 2 }' > main.tg
"${cli[@]}" check main.tg
printf '%s\n' 'import { result } from "./main.tg"' \
  'export const copy: number = result' > consumer.tg
"${cli[@]}" check consumer.tg
"${cli[@]}" build main.tg
grep -q 'export const result' .tangi/main.ts
