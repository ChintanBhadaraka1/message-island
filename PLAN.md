# Message Island: the plan

Goal: a very small always-on-top "dynamic island" that shows Microsoft Teams messages in real time on Windows, Linux and macOS,
with a public landing page, downloads and a setup guide. The owner wants a complete first version by 07:00 India time (01:30 UTC) on 1 Jan 2027.

## How it gets messages

It reads the notifications that Teams already gives to the operating system. No Microsoft sign-in, no Graph API, no server.
It can only show what Teams shows as a notification: muted chats, Do Not Disturb, the chat that is open in front, and messages read
elsewhere may give none. Say this plainly on the site and in the guide.

### Windows (first)
- `UserNotificationListener` through WinRT. As reported by several projects in 2026, `RequestAccessAsync`, `GetNotificationsAsync` and
  `RemoveNotification` work without package identity, but subscribing to `NotificationChanged` fails with 0x80070490 in an unpackaged
  program. Prove both on the Windows runner before building on them.
- So: a wake-up signal, then one read of the list. Try these signals and keep the cheapest reliable set:
  1. a `SetWinEventHook` for the notification banner window that Windows shows;
  2. a change watch (`ReadDirectoryChangesW`) on the user's Windows notification folder, only as a "something changed" signal.
     Never open or parse that database.
  3. a slow safety read (about every 3 to 5 s) for when banners are off or a signal is missed.
  If package identity turns out to be possible without a paid certificate and without scary steps for users, prefer the real event.
- Pick out Teams by app id (new Teams: `MSTeams_8wekyb3d8bbwe!MSTeams`; also classic, and Teams as a web app in Edge or Chrome if it can be
  recognised). Check the ids against current sources. The list of ids lives in one place and has tests.
- Access denied, revoked or not asked: the island says so and opens `ms-settings:privacy-notifications`. A revoked listener returns an
  empty list without an error, so check the access status before trusting an empty list.

### Linux
- Microsoft has no native Teams app for Linux: people use the web app in Edge, Chrome or Firefox, or the community "teams-for-linux" client.
- Watch `org.freedesktop.Notifications.Notify` calls on the session bus with a monitor connection (`BecomeMonitor`). It is event driven.
  Never replace the desktop's notification server. Also handle the portal route (`org.freedesktop.portal.Notification`) if browsers use it.
- Recognise Teams by app name, desktop entry and the web origin that browsers add. A plain browser notification that is not from Teams must
  not be shown.

### macOS
- There is no public API for other apps' notifications. Watch Notification Center's banners with an `AXObserver` on
  `com.apple.notificationcenterui` (needs the Accessibility permission). The layout changes between macOS versions, so the parser works on
  a plain tree, is tested on saved trees, and fails quietly.
- Do not read the notification database and never ask for Full Disk Access.
- The app is not signed with a paid Apple certificate; the guide must explain the first opening.

### The Teams setting everyone needs
Teams > Settings > Notifications: the notification style must be Windows (or Mac), not "Teams built-in", or nothing reaches the system.
The app can't see that setting. First start therefore shows a short setup view with this step, and a "Try it" button that plays a sample message.

## Targets

| | Target |
|---|---|
| Download | under 8 MB on Windows; as small as possible on the others |
| RAM, resting | under 30 MB |
| CPU, nothing happening | close to 0% |
| From notification to island | under 0.5 s, usually much less |

Measure, and write real numbers with the machine they were measured on. Never publish a number that was not measured.
"No delay" can only be promised from the moment the system has the notification. Teams' own delay is outside the app. Don't write "zero delay".

## Behaviour

- Resting: a very small pill with an unread count, or nothing at all when there is nothing unread (a setting; default: hide).
- New message: the island grows with sender, chat or channel, and a preview, then shrinks after about 6 s. Resting the pointer keeps it open.
- Several at once: a short queue; many from one chat become one card with a count. A burst of 100 must not freeze it or play 100 animations.
- Hover: the last few messages, newest first. Click a message: bring Teams to the front (open that chat only if the system offers a
  supported way). Dismiss one, or clear all.
- Calls and meeting notices: show them as such when they can be recognised, else as a normal message. The island never answers a call.
- Never the same notification twice, also after sleep, restart or a changed notification. Old notifications from before the start are only counted, not played.
- Hide text mode ("New message from Asha"), and hide sender too. Pause (for 1 hour, until tomorrow, until resumed). Do not cover full-screen
  apps, games or presentations, and hide text while the screen is known to be shared or recorded if the system tells us; on Windows offer
  "keep out of screenshots and screen sharing" (`SetWindowDisplayAffinity`), on by default.
- Optional: remove the system's own banner after showing it is OFF by default, and never removes anything that isn't from Teams.
- Tray menu, position, theme (system, dark, light), start with the system, shortcuts, single instance, several screens, scaling, sleep and wake,
  reduced motion, right-to-left text, emoji, very long names, empty bodies, and languages other than English.
- Privacy: message text lives in memory only (last 20), never on disk, never in logs, no network use at all. No update check in the first version.

## Decisions

- Reuse the window shell, glass, tray, settings, single instance, packaging and tests of the owner's Cricket Island
  (public: https://github.com/ChintanBhadaraka1/cricket-island, MIT, folder `rust/`). Copy what is needed and remove everything about cricket,
  networking and Android. Read its PLAN.md first: it explains hard-won choices.
- The crate is at the root of this repo. Slint with the software renderer, version pinned as in Cricket Island.
- Reading notifications (`src/source/`, one file per system) knows nothing about the UI. Text from notifications is untrusted: never panic,
  never treat it as markup, cut it to a safe length.
- Slint's royalty-free licence asks for credit: "Made with Slint" in the app and the Slint badge on the site and in the README.
- Name: Message Island, "for Microsoft Teams" only as a description. No Microsoft or Teams logo, icon or purple look-alike branding anywhere.
  Every public page says it is unofficial.

### What Windows does (item 1.3, measured on GitHub's PCs with Windows 11 build 26200, Server 2025 and Server 2022 on 31 Dec 2026)

`test/probe` sends made-up toasts and times everything; `.github/workflows/probe.yml` runs it again.

- Without package identity, `GetAccessStatus`, `RequestAccessAsync`, `GetNotificationsAsync` and `RemoveNotification` work, and
  `NotificationChanged` fails with 0x80070490. Windows 11 allowed access without asking; the two servers start with "Deny".
- **Chosen signal: `RegNotifyChangeKeyValue` on `HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings`.** For every
  notification, Windows writes `LastNotificationAddedTime` into the key of the app. The change came 6 to 58 ms (mostly 12 ms) after the
  toast was sent, every time, also with banners off and for five toasts in half a second. It costs nothing while nothing happens, and the
  value says which app it was, so the list is read only when Teams has a new notification.
- The banner hook (`EVENT_OBJECT_UNCLOAKED`) came after 0.09 to 0.2 s or not at all, and the watch on the notification folder came on only one of the
  three systems. Neither is used.
- Reading the list takes about 10 ms, but another project measured that each read makes Windows write about 6 MB to its database while a
  notification exists (github.com/devcode90/Dynamic-Island-for-Windows, issue 247). So there is no read every few seconds. The
  safety read is every 5 minutes until the signal has brought a message once, and then every hour. In between only the access is checked.
- After access is taken away in Settings, the status changes at once and reading fails with 0x80070005.
- **The listener does not hand over the website of a browser notification.** Teams in a plain browser tab can't be told apart from other
  websites on Windows, so it is not shown. Teams installed as an app from Edge or Chrome has its own app id.

### Teams draws its own banners on Windows (item 6.2, found on the owner's laptop on 1 Jan 2027)

- Version 0.9.0 showed nothing with the real Teams app. Today's app no longer uses Windows' notifications: Microsoft's help has a setting for
  the corner of the screen and none for a "Windows" style, and a moderator of Microsoft's forum wrote in 2024 that this style was removed. The
  README of github.com/luanmbrito/teams-notify says the same and names the window, `TeamsWebView`. Only public descriptions were used, no code.
- `src/source/teams_window.rs` waits for a window of that class (or of ms-teams.exe) that is shown, on top of others, small, and without a `|` in
  its title, and reads it through UI Automation. `popup.rs` finds the message by what is text and where it stands. Nobody has published how
  the real banner is built, so this was only tried with a banner made for the test (`test/teams`, a real WebView2 window).
- The menu can write a report of Teams' windows and the last banners with all texts blanked out, to adjust this to the real ones.
- The page inside only becomes readable when somebody asks for it, so the first banner takes longer. Measured with the made-up one: 0.19 s from the banner to the card, the slowest of 5 took 0.40 s. The toast way stays for the web app.

### What macOS does (item 2.3, tried on GitHub's Macs on 31 Dec 2026)

- GitHub's Macs give the Accessibility permission but have Notification Center turned off. `test/mac-center.sh` starts it, and the ignored
  test in `src/source/macos.rs` shows real notifications and reads them.
- macOS 26.7.3: the banner is an `AXNotificationCenterBanner` inside `AXNotificationListItems`, with the parts `title`, `subtitle` and `body`
  and a UUID that stays. Pages on the web say to skip that list; that is wrong for this version. The real tree is a test in `banners.rs`.
- macOS 15.8.3 has the same parts without the list around them. A banner of the test's own did not come up there, so only the shape of
  another one was seen.
- The name of the app is only in the description ("Microsoft Teams, Asha Rao, ..."). `AXStackingIdentifier` was empty.
- Old notifications look the same when Notification Center is opened. Known ids are remembered, and more than two at once are only counted.

## Progress

Take the first item that is not ticked.

### Phase 1: base and proof
- [x] 1.1 Bring over the shell from Cricket Island: it builds, shows an empty pill, renders named views with `--screenshot <file>`; tests, fmt, clippy pass
- [x] 1.2 `.github/workflows/build.yml`: format, clippy, tests, release builds on Windows, Linux and macOS for pushes to main; artifacts kept 7 days; actions pinned by commit; read-only permissions
- [x] 1.3 Proof on the Windows runner: a small test program sends a toast, the listener reads it, and each wake-up signal is timed. Write the result and the choice under Decisions
- [x] 1.4 Message model, Teams recognition, duplicates, queue and grouping as plain Rust with thorough tests

### Phase 2: reading messages
- [x] 2.1 Windows source with access flow and recovery
- [x] 2.2 Linux source, tested in the cloud against a private session bus with `Notify` calls shaped like Edge, Chrome, Firefox and teams-for-linux
- [x] 2.3 macOS source with the Accessibility flow and saved-tree tests

### Phase 3: the island
- [x] 3.1 Look: resting pill, message card, call card, dark and light, own icon; a design of its own that looks finished
- [x] 3.2 Hover list, click, dismiss, clear, queue and smooth size changes
- [x] 3.3 First-start setup view, permission-missing view, "Try it" sample
- [x] 3.4 Settings, tray menu, pause, hide text, shortcuts, position, theme, start with the system, single instance
- [x] 3.5 Full screen, screen sharing, several screens, scaling, sleep and wake, reduced motion

### Phase 4: files
- [x] 4.1 Windows setup file, per user, no admin rights, with install, update and removal tried on the Windows runner
- [x] 4.2 Linux .deb, AppImage and .tar.gz
- [x] 4.3 macOS app in a zip
- [x] 4.4 Size, RAM, CPU and delay measured on the runners; unused crates and features removed; numbers written in README.md

### Phase 5: public
- [x] 5.1 Landing page in `docs/` (GitHub Pages): what it is with real pictures of the app, a download for each system that picks the visitor's system first, honest limits, privacy, unofficial notice, Slint badge. Fast, works on phones, without tracking
- [x] 5.2 Setup guide `docs/guide.html`, step by step for each system: download, the "unknown app" warning, the permission, the Teams setting, start with the system, a table of problems and fixes, update and removal
- [x] 5.3 `.github/workflows/release.yml`: publishes the version of Cargo.toml when `RELEASE` on main names it, only if that release doesn't exist and every build passed; adds SHA-256 sums
- [x] 5.4 Full review of the behaviour list above, code, privacy promises and texts; fix what is missing
- [x] 5.5 Release 0.9.0 as a beta, then check that every download link on the live page works (released on 31 Dec 2026; all six links lead to their files and the checksums match, but the cloud may not open the live page itself, so that is in OWNER-CHECKS.md)

### Phase 6: wishes of the owner
- [x] 6.1 Only chosen people and groups: a star in the list, a file with names, and a switch
- [x] 6.2 Windows: read the banner that the Teams app draws itself, and a report for the case that it doesn't work
- [x] 6.3 Release 0.10.0 as a beta and link its files

## Assumptions

One line for each choice made without asking the owner.

- The live blur of Cricket Island's glass is left out: it needs a program that keeps looking at the screen, which costs power and doesn't suit an app for private messages. The glass is dense instead.
- Shortcuts are Ctrl+Alt+M (open the list) and Ctrl+Alt+Shift+M (pause), because Cricket Island already uses Ctrl+Alt+P and I.
- The icon is drawn by code (`src/icon.rs`); `setup/icons.sh` makes the picture files from it.
- On Linux, Firefox doesn't say which website a notification is from, so Teams in Firefox can't be shown there. The guide says so.
- Nobody has published what Teams' own notifications look like, so any text is accepted: the first line is the sender, and with three parts the middle one is the chat or channel. Calls are recognised by the usual words in some languages, only for the sign and a longer stay.
- When Teams comes to the front, everything counts as read: Teams itself shows there what is new.
- A look at the list also counts as read, so the small pill never stays for nothing.
- The uninstaller for Windows also deletes the settings file, because it holds nothing but choices.
- Artifacts of the builds can't be downloaded from the cloud (its network settings refuse the storage server), so the pictures that the tests save on Windows and macOS were not looked at. The owner's checks ask for a look there.
- The branches `claude/try-*`, `claude/mac-1` and `claude/probe` were only for trying things on GitHub's computers. The cloud may not delete branches, so the owner can.
- A notification that replaces another one (Linux) is a new message if its text is different: Teams on the web may use one notification for a whole chat, and a lost message is worse than one that shows twice.
- On macOS, one or two old notifications that were never on the screen before can play once when somebody opens Notification Center, because they look the same as new banners there.
- After the last start of a card, Windows is asked to take back the memory for painting (`SetProcessWorkingSetSize`). So the number at rest is very small, and the one while a message is shown is the honest one to publish.
- On keyboards where AltGr+M writes a letter, the shortcut for the list is Ctrl+Alt+Shift+M and there is none for the pause.
- The files for Linux are built on Ubuntu 24.04, so they run on Ubuntu 24.04, Debian 13 and newer. `setup/linux.sh` stops if the program needs a newer glibc.
- Until the release exists, the page says "Ready in a moment" instead of a link.
- Linux and macOS hand over the notifications of all apps. The program keeps nothing of those that aren't from Teams, except a fingerprint (a number) of a banner on macOS, to know it again.
- Item 5.4: two independent reviews of the code and the pages were made and their findings fixed. What is left on purpose: the island can't see full-screen apps that are native Wayland windows, and the click on a message can't open the chat itself.
- Item 6.1: names are written in a text file, because the island never takes the keyboard. A chosen person counts in every group, a name is found as whole words, and calls follow the same rule.
- Item 6.1: while nobody is chosen, everybody is shown. Messages from others stay among the last 20 in memory while there is room, so they can still be chosen, but they never count as new.
- Item 6.1: a group that Teams names after its people ("Asha, Ben, +2") must be chosen with its whole name, or every group with Asha in it would count.
- The released files have not been downloaded and the live page has not been opened from this cloud: its settings refuse GitHub's file servers and the page.
