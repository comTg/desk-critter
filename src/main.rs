mod animation;
mod model;
mod motion;
mod platform;
mod render;

fn main() -> std::process::ExitCode {
    match platform::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("desk-critter: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
