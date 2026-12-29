//! AC7: a broken or cut file shows a message and never crashes. Runs the player itself, so that a
//! crash anywhere in it fails the test. Its window appears without taking the focus.

mod common;

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use common::pipe::{AT_ONCE, Flow, Pipe};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_APP, WM_CLOSE,
};
use windows::core::BOOL;

const NOT_MEDIA: &str = "This file is damaged, or it is not a video or music file";
const ENDS_EARLY: &str = "The file ends early";
const DAMAGED: &str = "Parts of this file are damaged";

/// A player under test. It is killed, by its own handle, when the test is done with it.
struct Player {
    child: Child,
    lines: Receiver<String>,
    output: String,
}

impl Player {
    fn start(file: &Path, seconds: &str, seeks: &str) -> Player {
        let mut child = Command::new(env!("CARGO_BIN_EXE_feather-player"))
            .arg("--self-test")
            .arg(file)
            .args(["--seconds", seconds, "--seeks", seeks])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (send, lines) = channel();

        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });

        Player {
            child,
            lines,
            output: String::new(),
        }
    }

    /// Reads the output until a line starts with `start`.
    fn wait_for(&mut self, start: &str, limit: Duration) {
        let end = Instant::now() + limit;

        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(line) = self.lines.recv_timeout(left) else {
                panic!("no line \"{start}\":\n{}", self.output);
            };
            self.output += &line;
            self.output += "\n";

            if line.starts_with(start) {
                return;
            }
        }
    }

    /// Waits for the player to end, and collects the rest of its output.
    fn end(&mut self, limit: Duration) -> ExitStatus {
        let end = Instant::now() + limit;

        loop {
            let left = end.saturating_duration_since(Instant::now());

            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    self.output += &line;
                    self.output += "\n";
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("still running:\n{}", self.output),
            }
        }

        self.child.wait().unwrap()
    }

    /// Sends a message to the window of this player.
    fn post(&self, message: u32) {
        extern "system" fn find(window: HWND, search: LPARAM) -> BOOL {
            // SAFETY: `search` is the pointer to the pair below, which lives during EnumWindows.
            let (process, found) = unsafe { &mut *(search.0 as *mut (u32, Option<HWND>)) };
            let mut owner = 0;
            // SAFETY: both calls only ask about the window. `owner` is writable.
            unsafe {
                GetWindowThreadProcessId(window, Some(&mut owner));

                if owner == *process && IsWindowVisible(window).as_bool() {
                    *found = Some(window);
                }
            }

            true.into()
        }

        let limit = Instant::now() + Duration::from_secs(5);

        loop {
            let mut search: (u32, Option<HWND>) = (self.child.id(), None);
            // SAFETY: `find` gets the pointer to `search`, which outlives the call.
            unsafe { EnumWindows(Some(find), LPARAM(&raw mut search as isize)).ok() };

            if let Some(window) = search.1 {
                // SAFETY: posting to a window that is gone only fails.
                unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)).unwrap() };
                return;
            }

            assert!(Instant::now() < limit, "no window");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Both fail when it has ended.
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

/// Plays the file, and returns how the test ended and what it said about the file last.
fn check(name: &str, message: &str) -> (Option<i32>, String) {
    // The seeks land before and after the place where a file is cut.
    check_seeks(name, "2", message)
}

fn check_seeks(name: &str, seeks: &str, message: &str) -> (Option<i32>, String) {
    let mut player = Player::start(&common::media(name), "3", seeks);
    let status = player.end(Duration::from_secs(60));

    // 0 and 1 are the result of the test, 2 means that nothing could be played.
    assert!(matches!(status.code(), Some(0..=2)), "{name}: {status}");
    assert!(
        player.output.contains(&format!("message text={message}")),
        "{name}: {}",
        player.output
    );

    let summary = player.output.lines().last().unwrap_or_default();

    (status.code(), summary.into())
}

#[test]
fn a_file_that_is_cut_or_no_media_shows_a_message() {
    for (name, message) in [
        ("broken_empty.mkv", NOT_MEDIA),
        ("broken_text.mp4", NOT_MEDIA),
        ("broken_noise.mkv", NOT_MEDIA),
        // Its index is at the end, which is cut off.
        ("broken_cut.mp4", NOT_MEDIA),
        ("broken_header.mkv", ENDS_EARLY),
        ("broken_cut.mkv", ENDS_EARLY),
        ("broken_cut.flac", ENDS_EARLY),
        ("broken_cut_faststart.mp4", ENDS_EARLY),
    ] {
        check(name, message);
    }
}

#[test]
fn a_stream_that_is_damaged_shows_a_message() {
    // Without a seek, which leaves out pictures that nobody sees, damaged ones too.
    check_seeks("broken_holes.mkv", "0", DAMAGED);
    check("broken_picture.mkv", "The picture cannot be played");

    // Its pictures go on long after its sound has died, against silence that proves nothing.
    let (code, summary) = check("sound_dies.mkv", "The sound cannot be played");
    assert_eq!(code, Some(1), "{summary}");
    assert!(summary.contains("result=fail"), "{summary}");
    assert!(summary.contains("no-sound"), "{summary}");
}

#[test]
fn closing_while_a_file_opens_ends_the_player_as_failed() {
    let data = std::fs::read(common::media("sync_1080p.mkv")).unwrap();
    let hang = Flow {
        hang: true,
        ..AT_ONCE
    };
    let pipe = Pipe::serve(data[..2000].to_vec(), hang, ".mkv");
    let mut player = Player::start(&pipe.path, "30", "0");
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(pipe.readers(), 1, "not opening yet");

    player.post(WM_CLOSE);
    let status = player.end(Duration::from_secs(5));

    assert_eq!(status.code(), Some(1), "{}", player.output);
    assert!(player.output.contains("summary result=fail reasons=closed"));
}

#[test]
fn a_graphics_device_that_fails_twice_ends_the_test_with_an_error() {
    let mut player = Player::start(&common::media("sync_1080p.mkv"), "30", "0");
    player.wait_for("playing", Duration::from_secs(20));

    // The message that the renderer posts when the device is gone.
    player.post(WM_APP);
    player.wait_for("playing", Duration::from_secs(10));
    player.post(WM_APP);
    let status = player.end(Duration::from_secs(10));

    assert_eq!(status.code(), Some(2), "{}", player.output);
    assert!(
        player
            .output
            .contains("message text=The graphics device stopped")
    );
}
