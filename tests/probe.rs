//! Opening a file must not decode its cover, which may be far larger than the player accepts. This is
//! its own test program, so that only one file counts in the peak of the memory.

mod common;

use feather_player::media::{Media, Next, SoundFormat, Stop};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;

fn peak_megabytes() -> usize {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: `counters` is writable and `size` is its size.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) }.unwrap();

    counters.PeakWorkingSetSize / (1024 * 1024)
}

#[test]
fn opening_a_file_does_not_decode_a_cover_that_is_too_large() {
    // Loads what every file needs.
    drop(Media::open(&common::media("music.flac"), &Stop::default()).unwrap());
    let before = peak_megabytes();

    let (mut media, info) =
        Media::open(&common::media("music_huge_cover.mp3"), &Stop::default()).unwrap();
    assert!(media.cover(130).is_none());
    let grown = peak_megabytes() - before;

    assert!(info.has_audio && !info.has_video);
    assert!(grown < 60, "{grown} MB");
    let format = SoundFormat {
        rate: 48000,
        channels: 1,
        channel_mask: 0,
    };
    assert!(media.open_audio(format));
    assert!(matches!(media.next_sound(), Next::Data(_)));
}
