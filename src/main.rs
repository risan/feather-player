#![windows_subsystem = "windows"]

use std::path::PathBuf;

use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
};
use wren::selftest::SelfTest;
use wren::window::{self, Options};

const USAGE: &str = "usage: wren [file] | wren --self-test <file> --seconds N [--seeks N]";

fn options(arguments: &[String]) -> Option<Options> {
    match arguments {
        [] => Some(Options {
            file: None,
            test: None,
        }),
        [test, file, seconds_name, seconds, rest @ ..]
            if test == "--self-test" && seconds_name == "--seconds" =>
        {
            let seeks = match rest {
                [] => 0,
                [name, seeks] if name == "--seeks" => seeks.parse().ok()?,
                _ => return None,
            };

            Some(Options {
                file: Some(PathBuf::from(file)),
                test: Some(SelfTest::new(seconds.parse().ok()?, seeks)),
            })
        }
        [file] if !file.starts_with("--") => Some(Options {
            file: Some(PathBuf::from(file)),
            test: None,
        }),
        _ => None,
    }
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
