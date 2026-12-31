#!/bin/bash
# Makes the .deb and a portable .tar.gz. Usage: setup/linux.sh <program> <folder with Licences.txt, also for the results>
set -eu
app=$(realpath "$1"); mkdir -p "$2"; out=$(realpath "$2"); cd "$(dirname "$0")/.."
name=message-island
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
root=$work/debian/$name

# The pages promise that Ubuntu 24.04 and Debian 13 are new enough
newest=$(objdump -T "$app" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)
[ "$(printf '%s\n' "$newest" GLIBC_2.39 | sort -V | tail -1)" = GLIBC_2.39 ] || { echo "The program needs $newest"; exit 1; }

install -Dm755 "$app" "$root/usr/bin/$name"
install -Dm644 setup/$name.desktop "$root/usr/share/applications/$name.desktop"
install -Dm644 "$out/Licences.txt" "$root/usr/share/doc/$name/copyright"
for icon in setup/icons/*.png; do
  install -Dm644 "$icon" "$root/usr/share/icons/hicolor/$(basename "$icon" .png)x$(basename "$icon" .png)/apps/$name.png"
done

# Let Debian's own tool find the libraries that are needed
printf 'Source: %s\n\nPackage: %s\nArchitecture: amd64\n' $name $name > "$work/debian/control"
needs=$(cd "$work" && dpkg-shlibdeps -O "debian/$name/usr/bin/$name" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<C
Package: $name
Version: ${version/-/\~}
Architecture: amd64
Maintainer: ChintanBhadaraka1 <142715421+ChintanBhadaraka1@users.noreply.github.com>
Depends: $needs, xdg-utils
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Section: utils
Priority: optional
Homepage: https://github.com/ChintanBhadaraka1/message-island
Description: Teams messages in a small island on your screen
 Shows the notifications of Microsoft Teams (in Edge, Chrome or Teams for Linux)
 in a small island at the top of the screen. Unofficial: not made or endorsed by
 Microsoft.
C
dpkg-deb --root-owner-group -Zxz --build "$root" "$out/Message-Island-Linux.deb" >/dev/null
mkdir "$work/tar"; cp "$app" "$work/tar/$name"; cp "$out/Licences.txt" "$work/tar/"
tar -C "$work/tar" --owner=0 --group=0 -czf "$out/Message-Island-Linux.tar.gz" $name Licences.txt
