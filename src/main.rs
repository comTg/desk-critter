#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod animation;
mod attention;
mod behavior;
mod clock;
mod deck;
mod model;
mod motion;
mod platform;
mod prop;
mod render;
mod scene;
mod scene_art;
mod settings;
mod world;

fn main() -> std::process::ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("desk-critter {}", env!("CARGO_PKG_VERSION"));
        return std::process::ExitCode::SUCCESS;
    }
    match platform::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("desk-critter: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
