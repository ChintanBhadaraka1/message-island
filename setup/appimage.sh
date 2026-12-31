#!/bin/bash
# Makes the AppImage. Usage: setup/appimage.sh <program> <folder with Licences.txt, also for the result>
# Needs squashfs-tools. With RUNTIME=<file> it uses a runtime that is already there instead of downloading one.
set -eu
app=$(realpath "$1"); out=$(realpath "$2"); cd "$(dirname "$0")/.."
name=message-island
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT

# The small program that starts an AppImage, in the version that electron-builder uses.
# The checksum is the one in its npm package (app-builder-lib 26.18.0, out/toolsets/linux.js).
runtime=${RUNTIME:-}
if [ -z "$runtime" ]; then
  curl -fsSL --retry 3 -o "$work/tools.tar.gz" \
    https://github.com/electron-userland/electron-builder-binaries/releases/download/appimage@1.0.3/appimage-tools-runtime-20251108.tar.gz
  echo "84021a78ee214ae6fd33a2d62a92ba25542dd10bc86bf117a9b2d0bba44e7665  $work/tools.tar.gz" | sha256sum -c --quiet
  mkdir "$work/tools"; tar -xzf "$work/tools.tar.gz" -C "$work/tools"
  runtime=$(find "$work/tools" -name runtime-x64 | head -1)
fi
[ -s "$runtime" ] || { echo 'The AppImage runtime is missing'; exit 1; }

# Nothing is bundled: every desktop has the few libraries that the program needs
dir=$work/dir
install -Dm755 "$app" "$dir/usr/bin/$name"
install -Dm644 setup/$name.desktop "$dir/$name.desktop"
install -Dm644 setup/icons/256.png "$dir/$name.png"
ln -s $name.png "$dir/.DirIcon"
ln -s usr/bin/$name "$dir/AppRun"
{ cat "$out/Licences.txt"; printf '\r\n%s\r\n' 'This file starts with the AppImage runtime (MIT, https://github.com/AppImage/type2-runtime), which contains libfuse (LGPL-2.1), squashfuse (BSD-2-Clause), zstd, zlib and musl. Their source code and licences are linked there.'; } > "$dir/Licences.txt"

# An AppImage is the runtime with a packed folder right behind it
file=$out/Message-Island-Linux.AppImage
rm -f "$file"
mksquashfs "$dir" "$file" -offset "$(stat -Lc %s "$runtime")" -comp zstd -Xcompression-level 22 -all-root -noappend -no-xattrs -no-progress -quiet
dd if="$runtime" of="$file" conv=notrunc status=none
chmod 755 "$file"
