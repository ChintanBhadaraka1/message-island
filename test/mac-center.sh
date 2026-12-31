#!/bin/bash
# GitHub's Macs have Notification Center turned off. This starts it, so that the tests can show real banners there.
[ -n "${CI:-}" ] || { echo 'Only for GitHub.'; exit 1; }
plist=/System/Library/LaunchAgents/com.apple.notificationcenterui.plist
user=gui/$(id -u)
label=$(plutil -extract Label raw "$plist"); echo "label: $label"
launchctl enable "$user/$label"
launchctl bootstrap "$user" "$plist"; echo "bootstrap: $?"
launchctl kickstart "$user/$label"; echo "kickstart: $?"
sleep 5
pgrep -fl NotificationCenter || echo '::warning::Notification Center does not run on this Mac'
exit 0
