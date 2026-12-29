#!/usr/bin/env bash
# Run from a fresh copy of the compatibility project, on Linux or inside Kiri.
set -euo pipefail
platform=$1 version=$2 archives=$3 previous=$5
export HOME="$PWD/home" WINEDEBUG=-all
mkdir "$HOME"
runner=()
case $platform in
  linux-x64) installer=(mise);;
  linux-arm64)
    if [[ $(uname -m) == aarch64 ]]; then
      installer=(mise)
    else
      installer=(qemu-aarch64 /tools/mise)
      runner=(qemu-aarch64 -L /usr/aarch64-linux-gnu)
    fi;;
  windows-x64)
    export WINEPREFIX="$HOME/wine" XDG_RUNTIME_DIR="$HOME"
    runner=(/usr/lib/wine/wine64)
    installer=("${runner[@]}" /tools/mise.exe);;
  *) exit 2;;
esac
archive=tangi-$platform.tar.gz
prefix=file://
if [[ $platform == windows-x64 ]]; then
  archive=tangi-$platform.zip
  prefix=file:///Z:
fi
install_version() {
  local dir=$1 release=$2 checksum name=tangi file
  if [[ $release == "$previous" ]]; then name=floe; fi
  file=${archive/tangi-/$name-}
  checksum=$(awk -v file="$file" '$2 == file { print $1 }' "$dir/SHA256SUMS")
  [[ $checksum =~ ^[a-f0-9]{64}$ ]]
  "${installer[@]}" install "http:$name[url=$prefix$dir/$file,checksum=sha256:$checksum]@$release"
}
compile_version() {
  local release=$1 output=$2 bin name=tangi ext=tg
  if [[ $release == "$previous" ]]; then name=floe; ext=fl; fi
  bin=$("${installer[@]}" which --tool "http:$name@$release" "$name" | tr -d '\r')
  local cli=("${runner[@]}" "$bin")
  [[ $("${cli[@]}" --version | tr -d '\r') == "$name $release" ]]
  # Change only the disposable source suffixes; source text stays frozen.
  for directory in "source files" original; do
    for file in "$directory"/*.fl "$directory"/*.tg; do
      [[ -f $file ]] || continue
      [[ $file == *."$ext" ]] || mv "$file" "${file%.*}.$ext"
    done
  done
  diff -r original "source files"
  "${cli[@]}" check "source files"
  "${cli[@]}" build "source files" --emit js --out-dir "$output"
  for stem in index sample; do
    for suffix in js js.map d.ts; do test -s "$output/$stem.$suffix"; done
  done
  if [[ $output == upgrade/dist ]]; then
    # Conversion is one-way. Never apply it to the frozen current package.
    "${cli[@]}" check legacy --fix
    "${cli[@]}" migrate --from-035 legacy
    grep -q 'struct Sample' legacy/sample.tg
    "${cli[@]}" check legacy
    cp -R "$output" saved
    echo 'export const rejected: number = "wrong"' > "source files/rejected.tg"
    if "${cli[@]}" build "source files" --emit js --out-dir "$output" >failure.log 2>&1; then
      echo 'Invalid source replaced the staged release' >&2
      exit 1
    fi
    grep -q 'rejected.tg' failure.log
    diff -r saved "$output"
    rm "source files/rejected.tg"
    "${cli[@]}" build "source files" --emit js --out-dir "$output"
    diff -r saved "$output"
  fi
}
mv src "source files"
cp -R "source files" original
install_version "$4" "$previous"
compile_version "$previous" install/dist
install_version "$archives" "$version"
compile_version "$version" upgrade/dist
diff -r original "source files"
compile_version "$previous" rollback/dist
diff -r original "source files"
for stem in index sample; do
  for suffix in js d.ts; do cmp "install/dist/$stem.$suffix" "rollback/dist/$stem.$suffix"; done
done
