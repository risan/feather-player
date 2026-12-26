//! AC7: a broken or cut file shows a message and never crashes. Runs the player itself, so that a
//! crash anywhere in it fails the test. Its window appears without taking the focus.

mod common;

use std::process::Command;

const CANNOT_OPEN: &str = "The file cannot be opened";
const ENDS_EARLY: &str = "The file ends early";
const DAMAGED: &str = "Parts of this file are damaged";

#[test]
fn a_damaged_file_shows_a_message() {
    let cases = [
        ("broken_empty.mkv", CANNOT_OPEN),
        ("broken_text.mp4", CANNOT_OPEN),
        ("broken_noise.mkv", CANNOT_OPEN),
        // Its index is at the end, which is cut off.
        ("broken_cut.mp4", CANNOT_OPEN),
        ("broken_header.mkv", ENDS_EARLY),
        ("broken_cut.mkv", ENDS_EARLY),
        ("broken_cut.flac", ENDS_EARLY),
        ("broken_cut_faststart.mp4", ENDS_EARLY),
        ("broken_holes.mkv", DAMAGED),
    ];

    for (name, message) in cases {
        // The seeks land before and after the place where a file is cut.
        let result = Command::new(env!("CARGO_BIN_EXE_wren"))
            .arg("--self-test")
            .arg(common::media(name))
            .args(["--seconds", "8", "--seeks", "3"])
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&result.stdout);

        // 0 and 1 are the result of the test, 2 means that nothing could be played.
        assert!(
            matches!(result.status.code(), Some(0..=2)),
            "{name}: {}",
            result.status
        );
        assert!(
            output.contains(&format!("message text={message}")),
            "{name}: {output}"
        );
    }
}
