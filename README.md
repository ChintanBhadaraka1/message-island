<img src="docs/img/icon.png" width="72" alt="">

# Message Island

Shows each new Microsoft Teams message in a small island at the top of your screen, then gets out of the way.
Rust + Slint, for Windows, Linux and macOS. No account, no server, no tracking: everything stays on your computer.

**[Website and downloads](https://chintanbhadaraka1.github.io/message-island/)** · **[Setup guide](https://chintanbhadaraka1.github.io/message-island/guide.html)**

> **Unofficial.** Message Island is an independent project. It is not made, endorsed or supported by Microsoft. Microsoft Teams is a trademark of Microsoft.

![A message from Asha Rao in the island](docs/img/chat-dark.webp)

This is a beta. It was tested with made-up notifications on clean computers, and not yet with a real Teams account. The files are not signed, so Windows and macOS show a warning; the guide explains it.

## How it works

It reads the notifications that Teams gives to the system, and on Windows the banner that the Teams app draws itself. What Teams doesn't announce can't appear: muted chats, Do Not Disturb, the chat that is open in front of you.

| | How it learns about a message |
|---|---|
| Windows, Teams app | Windows tells when a small window of Teams appears. Its text is read through UI Automation, as a screen reader does, without a click and without taking the keyboard |
| Windows, Teams from Edge or Chrome | `UserNotificationListener`, woken up by the time that Windows notes for each app's last notification. No reading every few seconds |
| Linux | A listening connection to the session bus. The desktop's own notifications work as before |
| macOS | The Accessibility interface tells about changes in Notification Center's window. The notification database is never read |

Texts of other apps are never read on Windows, and thrown away at once on Linux and macOS. The last 20 messages are in memory only. The program contains no code for the network.

## Only some people and groups

A star in the list chooses a person or a group, and the star at the top shows only those. The names can also be written by hand, one on each line: **Choose people and groups…** in the menu opens the file (`chosen.txt`, next to the settings). Everybody else then brings no card and no number.

## How small it is

Measured by GitHub on 31 Dec 2026 on clean computers (Windows Server 2025, Ubuntu, macOS 26), with made-up messages:

| | Windows | Linux | macOS |
|---|---|---|---|
| Download | 3.5 MB setup file | 4.0 MB .deb, 5.7 MB AppImage | 4.0 MB zip |
| RAM | 10 MB while the pill is shown, 1.4 MB at rest | 15 MB at rest | 42 MB at rest, 47 MB with a message |
| Processor time at rest | none measured in 20 s | none measured in 10 s | 0.06 s in 20 s |
| From the notification to the island | 0.08 s (slowest of 10: 0.13 s) | 0.02 s (one try on another machine) | 0.15 s (slowest of 6: 0.21 s), until the text was read |

The time for Windows is for Windows' own notifications. From a made-up banner like the one that Teams draws itself, it was 0.19 s (slowest of 5: 0.40 s, on 1 Jan 2027).

On Windows the app hands back the memory for painting whenever nothing is shown, so the number at rest says little; its own memory was 7.4 MB. The Mac misses the goal of 30 MB. Teams' own delay comes before all of this and can't be changed from here.

## Build it yourself

With [Rust](https://rustup.rs) 1.95 or newer:

```
cargo run --release -- --demo
cargo test
cargo run --release -- --screenshot card.png --view group --backdrop
```

On Linux you also need `libfontconfig1-dev` (Debian and Ubuntu) or `fontconfig-devel` (Fedora), and `dbus-daemon` for the tests.

| Where | What |
|---|---|
| `src/source/` | Reading notifications, one file for each system, and `teams.rs`, which recognises Teams. No interface in here |
| `src/feed.rs` | What is new, what is unread, and which card comes next |
| `src/chosen.rs` | The chosen people and groups |
| `src/app.rs`, `src/view.rs`, `ui/` | The interface |
| `src/platform/` | Window, tray, menu and shortcuts for each system |
| `setup/`, `test/` | Setup files, and checks that GitHub runs on real Windows, Linux and macOS computers |

[PLAN.md](PLAN.md) explains the decisions and has the measurements behind them.

## Licence and credits

The code is under the [MIT licence](LICENSE). The licences of everything built into the program are in **Licences.txt**, which comes with it.
The window shell comes from [Cricket Island](https://github.com/ChintanBhadaraka1/cricket-island).

The interface is made with [Slint](https://slint.dev), used under its [royalty-free licence](https://slint.dev/terms-and-conditions):

[![Made with Slint](docs/img/slint.png)](https://slint.dev)
