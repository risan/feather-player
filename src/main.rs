#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::time::Duration;

use feather_player::selftest::SelfTest;
use feather_player::window::{self, Options};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
};

const USAGE: &str = "usage: feather-player [file] | feather-player --self-test <file> --seconds N [--seeks N] [--speed X] [--slow MS]";

fn options(arguments: &[String]) -> Option<Options> {
    let mut options = Options {
        file: None,
        test: None,
        speed: 1.0,
        slow: Duration::ZERO,
    };

    match arguments {
        [] => {}
        [test, file, seconds_name, seconds, rest @ ..]
            if test == "--self-test" && seconds_name == "--seconds" =>
        {
            let mut seeks = 0;

            for pair in rest.chunks(2) {
                match pair {
                    [name, value] if name == "--seeks" => seeks = value.parse().ok()?,
                    [name, value] if name == "--speed" => {
                        options.speed = value.parse().ok().filter(|x| (0.5..=2.0).contains(x))?;
                    }
                    // Simulates a slow decoder: each picture takes this much longer.
                    [name, value] if name == "--slow" => {
                        options.slow = Duration::from_millis(value.parse().ok()?);
                    }
                    _ => return None,
                }
            }

            options.file = Some(PathBuf::from(file));
            options.test = Some(SelfTest::new(seconds.parse().ok()?, seeks));
        }
        [file] if !file.starts_with("--") => options.file = Some(PathBuf::from(file)),
        _ => return None,
    }

    Some(options)
}

/// A program of the window subsystem has no console. Its output still works when redirected, and
/// this brings it to the console of a user who did not redirect it.
fn attach_console() {
    // SAFETY: both calls only read or set the standard handles of this process.
    unsafe {
        // Fails when there is no handle, which is the case that needs the console.
        if GetStdHandle(STD_OUTPUT_HANDLE).is_err() {
            AttachConsole(ATTACH_PARENT_PROCESS).ok();
        }
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();

    if arguments
        .first()
        .is_some_and(|first| first.starts_with("--"))
    {
        attach_console();
    }

    let Some(options) = options(&arguments) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };

    match window::run(options) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
}
