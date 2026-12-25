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
install_version() {
  local dir=$1 release=$2 checksum
  checksum=$(awk -v file="$archive" '$2 == file { print $1 }' "$dir/SHA256SUMS")
  [[ $checksum =~ ^[a-f0-9]{64}$ ]]
  "${installer[@]}" install "http:floe[url=$prefix$dir/$archive,checksum=sha256:$checksum]@$release"
}
compile_version() {
  local release=$1 output=$2 bin
  bin=$("${installer[@]}" which --tool "http:floe@$release" floe | tr -d '\r')
  local cli=("${runner[@]}" "$bin")
  [[ $("${cli[@]}" --version | tr -d '\r') == "floe $release" ]]
  "${cli[@]}" check "source files"
  "${cli[@]}" build "source files" --emit js --out-dir "$output"
  test -s "$output/index.js"
}
previous=0.13.0-privfloe.1
mv src "source files"
install_version "$4" "$previous"
compile_version "$previous" "old build"
install_version "$archives" "$version"
compile_version "$version" dist
compile_version "$previous" "rollback build"
cmp "old build/index.js" "rollback build/index.js"
for stem in index sample; do
  for suffix in js js.map d.ts; do test -s "dist/$stem.$suffix"; done
done
