#!/bin/bash
# Runs the real program on a Mac and checks its window. GitHub runs this for every push.
set -eu
app=$1
export ISLAND_PROFILE; ISLAND_PROFILE=$(mktemp -d)
cat > "$ISLAND_PROFILE/window.swift" <<'S'
import CoreGraphics
import AppKit
let pid = Int(CommandLine.arguments[1])!
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
for w in list where w["kCGWindowOwnerPID"] as? Int == pid {
  let b = w["kCGWindowBounds"] as! [String: Any]
  let v = ["X", "Y", "Width", "Height"].map { Int(truncating: b[$0] as! NSNumber) }
  print(w["kCGWindowLayer"] as! Int, v[0], v[1], v[2], v[3], Int(NSScreen.screens[0].frame.width))
}
S
swiftc -o "$ISLAND_PROFILE/window" "$ISLAND_PROFILE/window.swift"
# First at rest, with the setup done and no message
echo "ready = on" > "$ISLAND_PROFILE/settings.txt"
"$app" & p=$!
sleep 8
seconds() { ps -o cputime= -p $1 | awk -F: '{ print ($1 * 60 + $2) * 100 }'; }
a=$(seconds $p); sleep 20; b=$(seconds $p)
echo "::notice::Mac at rest: $(( $(ps -o rss= -p $p) / 1024 )) MB of RAM, $((b - a)) hundredths of a second of processor time in 20 seconds"
kill $p; wait $p || true

"$app" --demo & p=$!
sleep 6
kill -0 $p || { echo "FAILED: the island quit by itself"; exit 1; }
found=$("$ISLAND_PROFILE/window" $p); echo "windows (layer, x, y, width, height, screen width):"; echo "$found"
echo "$found" | awk '$4 > 100 && $5 < 200 { mid = $2 + $4 / 2 - $6 / 2; if (mid < 0) mid = -mid; if ($1 >= 25 && mid <= 2) ok = 1 } END { exit !ok }' \
  || { echo "FAILED: the island is not at the top in the middle"; kill $p; exit 1; }
echo "ok: the island is in the middle, above other windows"
echo "::notice::Mac, showing a message: $(( $(ps -o rss= -p $p) / 1024 )) MB"
a=$(ps -o cputime= -p $p); sleep 3; echo "CPU time: $a, 3 seconds later $(ps -o cputime= -p $p)"
kill $p
