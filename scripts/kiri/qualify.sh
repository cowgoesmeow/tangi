#!/usr/bin/env bash
# Run from a fresh copy of the compatibility project, on Linux or inside Kiri.
set -euo pipefail
platform=$1 version=$2 archives=$3
export HOME="$PWD/home" WINEDEBUG=-all
mkdir "$HOME"
runner=()
case $platform in
  linux-x64) installer=(mise);;
  linux-arm64)
    installer=(qemu-aarch64 /tools/mise)
    runner=(qemu-aarch64 -L /usr/aarch64-linux-gnu);;
  windows-x64)
    export WINEPREFIX="$HOME/wine" XDG_RUNTIME_DIR="$HOME"
    runner=(/usr/lib/wine/wine64)
    installer=("${runner[@]}" /tools/mise.exe);;
  *) exit 2;;
esac
archive=floe-$platform.tar.gz
prefix=file://
if [[ $platform == windows-x64 ]]; then
  archive=floe-$platform.zip
  prefix=file:///Z:
fi
checksum=$(awk -v file="$archive" '$2 == file { print $1 }' "$archives/SHA256SUMS")
[[ $checksum =~ ^[a-f0-9]{64}$ ]]
"${installer[@]}" install "http:floe[url=$prefix$archives/$archive,checksum=sha256:$checksum]@$version"
bin=$("${installer[@]}" which --tool "http:floe@$version" floe | tr -d '\r')
cli=("${runner[@]}" "$bin")
[[ $("${cli[@]}" --version | tr -d '\r') == "floe $version" ]]
"${cli[@]}" check src
"${cli[@]}" build src --emit js --out-dir dist
for stem in index sample; do
  for suffix in js js.map d.ts; do test -s "dist/$stem.$suffix"; done
done
