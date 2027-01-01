//! Message Island: shows Microsoft Teams messages in a small glass island at the top of the screen. Unofficial.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod chosen;
mod feed;
mod glass;
mod icon;
mod paint;
mod pictures;
mod platform;
mod settings;
mod source;
mod view;

use std::process::ExitCode;

slint::include_modules!();

const HELP: &str = "Message Island
  --demo                    play made-up messages instead of reading real ones
  --screenshot <file.png>   save a picture of the island and quit, with:
      --view <name>         pill, card, chat, group, call, missed, meeting, many, long, plain, hidden, list,
                            choosing, only, unchosen, empty, setup, denied, permission or menu
      --hover               with the pointer on it
      --light               light theme
      --scale <number>      display scaling (default 2)
      --backdrop            put a made-up desktop behind it
  --icon <file.png>         save the app's icon and quit, with:
      --size <pixels>       (default 256)";

pub type Outcome = Result<(), Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    if has("--help") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let done = if let Some(file) = value("--screenshot") {
        pictures::take(&pictures::Shot {
            file: file.into(),
            view: value("--view").unwrap_or_else(|| "pill".into()),
            scale: value("--scale").and_then(|s| s.parse().ok()).unwrap_or(2.0f32).clamp(0.5, 4.0),
            dark: !has("--light"),
            backdrop: has("--backdrop"),
            hover: has("--hover"),
        })
    } else if let Some(file) = value("--icon") {
        let size = value("--size").and_then(|s| s.parse().ok()).unwrap_or(256u32).clamp(8, 1024);
        pictures::save_icon(file.as_ref(), size)
    } else {
        app::run(app::Options { demo: has("--demo") })
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
