#!/bin/bash
# Tries the files for Linux on a clean PC: installs and removes the .deb, starts the AppImage and the .tar.gz.
# Usage: test/files.sh <.deb> <.AppImage> <.tar.gz>
set -eu
[ -n "${CI:-}" ] || { echo 'This installs a package, so it only runs on GitHub.'; exit 1; }
deb=$(realpath "$1"); image=$(realpath "$2"); tar=$(realpath "$3")
sudo apt-get install -y "$deb" >/dev/null
command -v message-island; [ -f /usr/share/applications/message-island.desktop ]
echo 'ok: the .deb installs'
sudo apt-get remove -y message-island >/dev/null
[ ! -e /usr/bin/message-island ] && echo 'ok: it is removed again'
opens() {
  cat > "$HOME/try.sh" <<'T'
set -eu
openbox >/dev/null 2>&1 & sleep 1
"$1" --demo & p=$!
for _ in $(seq 40); do sleep 0.25; xdotool search --onlyvisible --name '^Message Island$' >/dev/null 2>&1 && break; done
xdotool search --onlyvisible --name '^Message Island$' >/dev/null 2>&1 || { echo "FAILED: $2"; kill $p; exit 1; }
echo "ok: $2"; pkill -x AppRun || kill $p; wait $p || true
T
  ISLAND_PROFILE=$(mktemp -d) xvfb-run -a -s '-screen 0 1280x720x24' dbus-run-session bash "$HOME/try.sh" "$1" "$2"
}
opens "$image" 'the AppImage opens without installing'
APPIMAGE_EXTRACT_AND_RUN=1 opens "$image" 'the AppImage opens without FUSE'
mkdir -p /tmp/portable; tar -C /tmp/portable -xzf "$tar"; opens /tmp/portable/message-island 'the program from the .tar.gz opens'
