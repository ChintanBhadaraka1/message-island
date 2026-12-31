#!/bin/bash
# Tries the island on a virtual screen with made-up notifications. Usage: test/island.sh <program> [folder for pictures]
# Needs xvfb, xdotool, openbox, xterm, dbus and python3-dbus. It starts its own screen and its own message bus.
set -eu
app=$(realpath "$1"); here=$(cd "$(dirname "$0")" && pwd); pictures=${2:-}
[ -z "$pictures" ] || { mkdir -p "$pictures"; pictures=$(realpath "$pictures"); }
if [ -z "${ISLAND_TEST:-}" ]; then
  export ISLAND_TEST=1
  exec xvfb-run -a -s '-screen 0 1280x720x24' dbus-run-session -- "$0" "$app" "$pictures"
fi
export ISLAND_PROFILE; ISLAND_PROFILE=$(mktemp -d); trap 'rm -rf "$ISLAND_PROFILE"' EXIT
p= WIDTH=0 HEIGHT=0 X=0 Y=0
check() { if eval "$2"; then echo "ok: $1"; else echo "FAILED: $1 (${WIDTH:-} x ${HEIGHT:-})"; picture failed; kill $p 2>/dev/null; exit 1; fi; }
size() {
  WIDTH=0 HEIGHT=0 X=0 Y=0
  local w; w=$(xdotool search --onlyvisible --name '^Message Island$' 2>/dev/null | tail -1) || true
  [ -z "$w" ] || eval "$(xdotool getwindowgeometry --shell "$w")"
}
visible() { size; [ $WIDTH -gt 0 ]; }
until_ok() { for _ in $(seq "${2:-40}"); do size; if eval "$1"; then return 0; fi; sleep 0.1; done; return 1; }
picture() { [ -z "$pictures" ] || import -window root "$pictures/$1.png" 2>/dev/null || true; }
teams() { ${PYTHON:-/usr/bin/python3} "$here/notify.py" teams-for-linux "$@"; }
move() { xdotool mousemove $(($1 - 9)) "$2"; sleep 0.1; xdotool mousemove "$1" "$2"; sleep 0.4; } # a pointer never jumps
away() { xdotool mousemove 100 600; }
# The window is the island and 22 pixels around it, so a card is 416 wide and a pill about 100
openbox >/dev/null 2>&1 & sleep 1; away

# Stands in for the program that opens pages, and notes what it was asked to open
mkdir "$ISLAND_PROFILE/bin"; printf '#!/bin/sh\necho "$1" >> "%s/opened"\n' "$ISLAND_PROFILE" > "$ISLAND_PROFILE/bin/xdg-open"
chmod +x "$ISLAND_PROFILE/bin/xdg-open"; export PATH="$ISLAND_PROFILE/bin:$PATH"

"$app" & p=$!
check 'the setup view opens on the first start' 'until_ok "[ \$HEIGHT -gt 350 ]"'
sleep 0.5; picture setup
size; move $((X + 74)) $((Y + HEIGHT - 91)); xdotool click 1
check 'Try it shows a sample message' 'until_ok "[ \$WIDTH = 416 ]"'
away
check 'and then the setup view comes back' 'until_ok "[ \$HEIGHT -gt 350 ]" 100'
sleep 0.5; size; move $((X + 160)) $((Y + HEIGHT - 91)); xdotool click 1; sleep 0.8; away
check 'Done closes it, and nothing is left on the screen' 'until_ok "[ \$WIDTH = 0 ]"'
check 'the choice is saved' 'grep -q "ready = on" "$ISLAND_PROFILE/settings.txt"'

teams 'Asha Rao' 'Lunch at one?'
check 'a message brings a card' 'until_ok "[ \$WIDTH = 416 ]" 15'
check 'it is in the middle at the top' '[ $((X + WIDTH / 2)) = 640 ] && [ $Y -lt 0 ]'
sleep 0.5; picture card
check 'it shrinks to a pill' 'until_ok "[ \$WIDTH -gt 0 ] && [ \$WIDTH -lt 160 ]" 90'
picture pill
${PYTHON:-/usr/bin/python3} "$here/notify.py" Mail 'Shop' 'Sale'; sleep 0.7
check 'other apps change nothing' 'size; [ $WIDTH -lt 160 ]'
xdotool mousemove 640 20
check 'pointing at the pill opens the list' 'until_ok "[ \$WIDTH = 436 ]"'
sleep 0.5; picture list
xdotool click 3
check 'a right click opens the menu' 'until_ok "[ \$HEIGHT -gt 400 ]"'
sleep 0.5; picture menu; away
check 'whoever saw the list has read it, so everything goes' 'until_ok "[ \$WIDTH = 0 ]"'
xdotool key ctrl+alt+m
check 'Ctrl+Alt+M opens the list' 'until_ok "[ \$WIDTH = 436 ]"'
xdotool key ctrl+alt+m
check 'and closes it' 'until_ok "[ \$WIDTH = 0 ]"'

xdotool key ctrl+alt+shift+m; sleep 0.3; teams 'Asha Rao' 'During a pause'; sleep 1
check 'a pause only counts' 'size; [ $WIDTH -gt 0 ] && [ $WIDTH -lt 160 ]'
picture paused
xdotool key ctrl+alt+shift+m; sleep 0.3
start=$(date +%s%N); teams 'Person' 'Burst' 100
check 'a burst of 100 brings one card' 'until_ok "[ \$WIDTH = 416 ]"'
sleep 1; picture burst
xdotool mousemove 640 25; sleep 9
check 'the card stays while the pointer is on it' 'size; [ $WIDTH = 416 ]'
xdotool mousemove 640 400
"$app"
check 'opening the app again shows the list' 'until_ok "[ \$WIDTH = 436 ]"'
xdotool key ctrl+alt+m
check 'which closes again' 'until_ok "[ \$WIDTH = 0 ]"'

teams 'Asha Rao' 'Click me'; until_ok '[ $WIDTH = 416 ]'; sleep 0.5
xdotool mousemove 640 40; sleep 0.3; xdotool click 1
check 'a click on a card opens Teams, and the card goes' 'until_ok "[ \$WIDTH = 0 ]" && grep -qx "https://teams.microsoft.com/" "$ISLAND_PROFILE/opened"'
away; teams 'Asha Rao' 'Not now'; until_ok '[ $WIDTH = 416 ]'; sleep 0.5
move 803 29; xdotool click 1
check 'the cross takes a card away without opening anything' 'until_ok "[ \$WIDTH = 0 ]" && [ "$(wc -l < "$ISLAND_PROFILE/opened")" = 1 ]'
away; xdotool key ctrl+alt+m; sleep 0.8; move 715 32; xdotool click 1; sleep 0.8
check 'Clear all empties the list' 'size; [ $HEIGHT = 170 ]'
away; until_ok '[ $WIDTH = 0 ]'
for n in 1 2 3; do teams "Person $n" 'For the list'; done; xdotool key ctrl+alt+m; sleep 0.8
check 'the list has three messages' 'size; [ $HEIGHT = 240 ]'
move 815 68; picture row; xdotool click 1; sleep 0.8
check 'the cross in the list takes one of them away' 'size; [ $HEIGHT = 192 ] && [ $WIDTH = 436 ]'
away; until_ok '[ $WIDTH = 0 ]'

xterm -fullscreen -e sleep 60 & x=$!; sleep 1.5
teams 'Asha Rao' 'During a film'; sleep 1
check 'nothing covers a full-screen app' 'size; [ $WIDTH = 0 ]'
kill $x
check 'afterwards the pill tells what was missed' 'until_ok "[ \$WIDTH -gt 0 ] && [ \$WIDTH -lt 160 ]"'
xterm -T 'Chat | Microsoft Teams' -e sleep 60 & x=$!
check 'whoever goes to Teams needs no pill' 'until_ok "[ \$WIDTH = 0 ]"'
kill $x; sleep 0.5; away

a=$(cut -d' ' -f14,15 /proc/$p/stat | tr ' ' +); sleep 10; b=$(cut -d' ' -f14,15 /proc/$p/stat | tr ' ' +)
echo "::notice::Linux at rest: $(( $(sed -n 's/VmRSS:[^0-9]*\([0-9]*\).*/\1/p' /proc/$p/status) / 1024 )) MB of RAM, $((b - a)) hundredths of a second of processor time in 10 seconds"
check 'it does nothing while nothing happens' '[ $((b - a)) -le 2 ]'
! grep -rlE 'Asha|Lunch|Burst' "$ISLAND_PROFILE" || { echo 'FAILED: a message is on the disk'; exit 1; }
echo 'ok: no message is on the disk'
kill $p; wait $p && echo 'ok: it quits cleanly'
