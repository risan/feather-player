//! A picture decoder that is slower than real time skips pictures to stay with the sound.

mod common;

use std::process::Command;

#[test]
fn a_slow_decoder_skips_pictures_to_stay_with_the_sound() {
    // Each picture takes 45 ms more, and the file has one every 33 ms.
    let output = Command::new(env!("CARGO_BIN_EXE_feather-player"))
        .arg("--self-test")
        .arg(common::media("sync_1080p.mkv"))
        .args(["--seconds", "10", "--slow", "45"])
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&output.stdout);
    let number = |line: &str, name: &str| -> f64 {
        let value = line
            .split(name)
            .nth(1)
            .and_then(|rest| rest.split(' ').next());

        value.and_then(|value| value.parse().ok()).unwrap()
    };
    let shown: Vec<(f64, f64)> = output
        .lines()
        .filter(|line| line.starts_with("sync "))
        .map(|line| (number(line, " picture="), number(line, " diff_ms=")))
        .collect();

    // A picture may be half a second late before all but the key pictures are left out, and it gets
    // near that where the file has few pictures that no other one needs. Without skipping, it is 3 s
    // late by the end.
    let worst = shown.iter().map(|shown| shown.1.abs()).fold(0.0, f64::max);
    assert!(worst < 600.0, "{worst} ms apart:\n{output}");
    assert!(shown.len() > 60, "{} pictures:\n{output}", shown.len());
    assert!(shown.last().is_some_and(|shown| shown.0 > 8.0), "{output}");
}
