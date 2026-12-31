<img src="docs/img/icon.png" width="72" alt="">

# Message Island

Shows each new Microsoft Teams message in a small island at the top of your screen, then gets out of the way.
Rust + Slint, for Windows, Linux and macOS. No account, no server, no tracking: everything stays on your computer.

**[Website and downloads](https://chintanbhadaraka1.github.io/message-island/)** · **[Setup guide](https://chintanbhadaraka1.github.io/message-island/guide.html)**

> **Unofficial.** Message Island is an independent project. It is not made, endorsed or supported by Microsoft. Microsoft Teams is a trademark of Microsoft.

![A message from Asha Rao in the island](docs/img/chat-dark.webp)

This is a beta. It was tested with made-up notifications on clean computers, and not yet with a real Teams account. The files are not signed, so Windows and macOS show a warning; the guide explains it.

## How it works

It reads the notifications that Teams gives to the system. What Teams doesn't show as a notification can't appear: muted chats, Do Not Disturb, the chat that is open in front of you.

| | How it learns about a message |
|---|---|
| Windows | `UserNotificationListener`, woken up by the time that Windows notes for each app's last notification. No reading every few seconds |
| Linux | A listening connection to the session bus. The desktop's own notifications work as before |
| macOS | The Accessibility interface tells about changes in Notification Center's window. The notification database is never read |

Texts of other apps are never read on Windows, and thrown away at once on Linux and macOS. The last 20 messages are in memory only. The program contains no code for the network.

@@NUMBERS@@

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
| `src/app.rs`, `src/view.rs`, `ui/` | The interface |
| `src/platform/` | Window, tray, menu and shortcuts for each system |
| `setup/`, `test/` | Setup files, and checks that GitHub runs on real Windows, Linux and macOS computers |

[PLAN.md](PLAN.md) explains the decisions and has the measurements behind them.

## Licence and credits

The code is under the [MIT licence](LICENSE). The licences of everything built into the program are in **Licences.txt**, next to it.
The window shell comes from [Cricket Island](https://github.com/ChintanBhadaraka1/cricket-island).

The interface is made with [Slint](https://slint.dev), used under its [royalty-free licence](https://slint.dev/terms-and-conditions):

[![Made with Slint](docs/img/slint.png)](https://slint.dev)
