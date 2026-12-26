//! AC1: the graphics card decodes H.264, HEVC 10-bit, VP9 and AV1, and the processor decodes other
//! formats. The files come from `scripts/make-media.sh`.

mod common;

use common::pipe::{AT_ONCE, Pipe};
use wren::media::{Media, Next, Pixels, Sought, SoundFormat, Stop};
use wren::video::Gpu;

fn decode(name: &str, on_the_card: bool, ten_bit: bool) {
    let gpu = Gpu::new().expect("a D3D11 device");
    let (mut media, info) = Media::open(&common::media(name), &Stop::default()).unwrap();
    assert!(info.has_video, "{name} has no picture stream");
    assert_eq!(
        media.open_video(Some(&gpu.device)),
        Some(on_the_card),
        "{name}"
    );

    let mut last = -1.0;

    for number in 0..90 {
        let Next::Data(picture) = media.next_picture() else {
            panic!("{name}: no picture {number}");
        };
        let in_texture = matches!(picture.pixels(), Pixels::Texture { .. });
        assert_eq!(in_texture, on_the_card, "{name}: picture {number}");
        assert_eq!(picture.ten_bit(), ten_bit, "{name}: picture {number}");
        assert!(picture.time() > last, "{name}: time goes back at {number}");
        last = picture.time();
    }

    assert_eq!(media.damage(), 0, "{name}");
}

#[test]
fn h264_on_the_card() {
    decode("h264_1080p.mkv", true, false);
}

#[test]
fn hevc_10_bit_on_the_card() {
    decode("hevc_4k10.mkv", true, true);
}

#[test]
fn vp9_on_the_card() {
    decode("vp9_1080p.webm", true, false);
}

#[test]
fn av1_on_the_card() {
    decode("av1_1080p.mkv", true, false);
}

#[test]
fn mpeg4_on_the_processor() {
    decode("mpeg4.avi", false, false);
}

#[test]
fn h264_10_bit_on_the_processor() {
    decode("h264_10bit.mkv", false, true);
}

#[test]
fn cover_art_is_not_video() {
    let (_, info) = Media::open(&common::media("music.mp3"), &Stop::default()).unwrap();
    assert!(!info.has_video);
    assert!(info.has_audio);
}

/// A cover is cut square and scaled to its place, and the file's own copy is read only once.
#[test]
fn a_cover_comes_in_the_size_that_it_is_shown() {
    let (mut media, _) =
        Media::open(&common::media("music_big_cover.mp3"), &Stop::default()).unwrap();

    let cover = media.cover(130).expect("a cover");

    assert_eq!(cover.len(), 130 * 130 * 4);
    assert!(cover.chunks(4).any(|pixel| pixel[..3] != [0, 0, 0]));
    assert!(media.cover(130).is_none(), "the big one is still there");
}

/// The sides of these covers are red and blue, and their middle square is green.
#[test]
fn a_cover_that_is_not_square_is_cut_to_its_middle() {
    for name in ["cover_wide.mp3", "cover_wide_jpeg.mp3", "cover_tall.mp3"] {
        let (mut media, _) = Media::open(&common::media(name), &Stop::default()).unwrap();

        let cover = media.cover(100).expect(name);

        // BGRA.
        assert!(
            cover
                .chunks(4)
                .all(|pixel| pixel[0] < 60 && pixel[1] > 200 && pixel[2] < 60),
            "{name}"
        );
    }
}

/// A file that cannot go back is opened again, which reads its cover again.
#[test]
fn a_cover_does_not_stay_when_a_file_is_opened_again() {
    let data = std::fs::read(common::media("music_big_cover.mp3")).unwrap();
    let pipe = Pipe::serve(data, AT_ONCE, ".mp3");
    let (mut media, _) = Media::open(&pipe.path, &Stop::default()).unwrap();
    assert!(media.open_audio(MONO));
    assert!(media.cover(130).is_some());

    assert_eq!(media.seek(10.0), Sought::AtStart);

    assert_eq!(pipe.readers(), 2);
    assert!(media.cover(130).is_none(), "the big one is back");
    assert!(matches!(media.next_sound(), Next::Data(_)));
}

#[test]
fn a_file_that_cannot_be_opened_is_explained_in_plain_words() {
    let why = |path: &std::path::Path| match Media::open(path, &Stop::default()) {
        Ok(_) => panic!("{} opens", path.display()),
        Err(why) => why,
    };
    let nowhere = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("media/nowhere.mp4");

    assert_eq!(
        why(&nowhere),
        "Wren cannot find this file. It may have been moved or deleted"
    );
    assert_eq!(
        why(nowhere.parent().unwrap()),
        "Wren may not open this file. You may lack permission, or another program uses it"
    );
    assert_eq!(
        why(&common::media("broken_noise.mkv")),
        "This file is damaged, or it is not a video or music file"
    );
    assert_eq!(
        why(&common::media("names_hls.m3u8")),
        "Wren does not play this kind of file"
    );
}

/// The filter that changes the speed holds sound back. A jump of the times must not lose it.
#[test]
fn another_speed_keeps_the_sound_before_a_jump_of_the_times() {
    // Seconds of the file that the sound before the jump covers.
    let before_the_jump = |speed: f64| {
        let (mut media, _) =
            Media::open(&common::media("sound_gap.mkv"), &Stop::default()).unwrap();
        assert!(media.open_audio(MONO));
        media.set_speed(speed);
        let mut seconds = 0.0;

        while let Next::Data(sound) = media.next_sound() {
            if sound.time < 2.5 {
                seconds += sound.samples.len() as f64 / f64::from(MONO.rate) * speed;
            }
        }

        seconds
    };
    let all = before_the_jump(1.0);

    for speed in [0.5, 2.0] {
        let kept = before_the_jump(speed);
        assert!((kept - all).abs() < 0.03, "{kept} s of {all} s at {speed}");
    }
}

#[test]
fn the_tags_of_a_music_file_are_read() {
    let path = common::media("drive/Songs/02 Quiet Harbour.flac");
    let (media, _) = Media::open(&path, &Stop::default()).unwrap();
    let tags = media.tags();

    assert_eq!(
        (
            tags.title.as_str(),
            tags.artist.as_str(),
            tags.album.as_str()
        ),
        ("Quiet Harbour", "The Paper Lanterns", "Small Hours")
    );
    assert_eq!(tags.format, "FLAC \u{b7} 48 kHz \u{b7} 16-bit");
}

/// The sync test trusts these times, so check them against sound whose place is known.
#[test]
fn sound_keeps_its_place_in_time() {
    let format = SoundFormat {
        rate: 44100,
        channels: 1,
        channel_mask: 0,
    };
    let (mut media, _) = Media::open(&common::media("onset.mkv"), &Stop::default()).unwrap();
    assert!(media.open_audio(format));

    for start in [0.0, 3.0] {
        assert_eq!(media.seek(start), Sought::There);

        loop {
            let Next::Data(sound) = media.next_sound() else {
                panic!("the tone never starts");
            };

            if let Some(at) = sound.samples.iter().position(|sample| sample.abs() > 0.01) {
                let onset = sound.time + at as f64 / f64::from(format.rate);
                assert!((onset - 5.0).abs() < 0.005, "tone at {onset}, from {start}");
                break;
            }
        }
    }
}

/// Another speed gives more or fewer samples of the same tone: the pitch stays, and the times stay
/// those of the file.
#[test]
fn another_speed_keeps_the_pitch_and_the_place() {
    let rate = f64::from(MONO.rate);

    for speed in [0.5, 1.25, 2.0] {
        let (mut media, _) = Media::open(&common::media("onset.mkv"), &Stop::default()).unwrap();
        assert!(media.open_audio(MONO));
        media.set_speed(speed);
        let mut samples = Vec::new();
        let mut onset = None;

        while let Next::Data(sound) = media.next_sound() {
            let loud = sound.samples.iter().position(|sample| sample.abs() > 0.01);
            onset = onset.or(loud.map(|at| sound.time + at as f64 / rate * speed));
            samples.extend_from_slice(sound.samples);
        }

        // Ten seconds of sound, the second half of it the tone.
        let seconds = samples.len() as f64 / rate;
        assert!(
            (seconds - 10.0 / speed).abs() < 0.1,
            "{seconds} s at {speed}x"
        );
        let onset = onset.expect("the tone");
        assert!((onset - 5.0).abs() < 0.05, "tone at {onset} at {speed}x");

        let second = &samples[samples.len() - 44100..];
        let waves = second
            .windows(2)
            .filter(|two| two[0] < 0.0 && two[1] >= 0.0);
        let pitch = waves.count();
        assert!((435..=445).contains(&pitch), "{pitch} Hz at {speed}x");
    }
}

/// What playing a file to its end gives.
#[derive(Default)]
struct Played {
    /// Time of each picture, and whether it is in memory.
    pictures: Vec<(f64, bool)>,
    sound_frames: usize,
    picture_failed: bool,
    sound_failed: bool,
    damage: u32,
}

/// Reads both streams side by side, as the player does.
fn play(name: &str, format: SoundFormat) -> Played {
    let gpu = Gpu::new().expect("a D3D11 device");
    let (mut media, info) = Media::open(&common::media(name), &Stop::default()).unwrap();
    let mut played = Played::default();
    let mut picture_done = !info.has_video || media.open_video(Some(&gpu.device)).is_none();
    let mut sound_done = !info.has_audio || !media.open_audio(format);

    // How far each stream was read. The one that is behind goes next, as in the player.
    let (mut picture_at, mut sound_at) = (0.0, 0.0);

    while !picture_done || !sound_done {
        let before = (picture_done, sound_done);
        let mut picture_turn = !picture_done && (sound_done || picture_at <= sound_at);
        let mut moved = false;

        // The other stream gets its turn when this one is blocked.
        for _ in 0..2 {
            if picture_turn && !picture_done {
                match media.next_picture() {
                    Next::Data(picture) => {
                        let in_memory = matches!(picture.pixels(), Pixels::Memory { .. });
                        played.pictures.push((picture.time(), in_memory));
                        picture_at = picture.time();
                        moved = true;
                    }
                    Next::End => picture_done = true,
                    Next::Failed => (picture_done, played.picture_failed) = (true, true),
                    Next::Blocked => {}
                    Next::Interrupted => panic!("nothing stops it"),
                }
            } else if !picture_turn && !sound_done {
                match media.next_sound() {
                    Next::Data(sound) => {
                        played.sound_frames += sound.samples.len() / usize::from(format.channels);
                        sound_at = sound.time;
                        moved = true;
                    }
                    Next::End => sound_done = true,
                    Next::Failed => (sound_done, played.sound_failed) = (true, true),
                    Next::Blocked => {}
                    Next::Interrupted => panic!("nothing stops it"),
                }
            }

            if moved {
                break;
            }

            picture_turn = !picture_turn;
        }

        assert!(
            moved || before != (picture_done, sound_done),
            "{name}: a stream waits for ever"
        );
    }

    played.damage = media.damage();

    played
}

const MONO: SoundFormat = SoundFormat {
    rate: 44100,
    channels: 1,
    channel_mask: 0,
};
const STEREO: SoundFormat = SoundFormat {
    rate: 44100,
    channels: 2,
    channel_mask: 4 | 8,
};

/// Ten seconds of sound, converted from 48 kHz. Without the last samples of the converter it would
/// be short.
#[test]
fn sound_is_complete_and_says_its_own_length() {
    for format in [MONO, STEREO] {
        let (mut media, _) = Media::open(&common::media("onset.mkv"), &Stop::default()).unwrap();
        assert!(media.open_audio(format));
        let mut samples = 0;

        while let Next::Data(sound) = media.next_sound() {
            samples += sound.samples.len();
        }

        let frames = samples / usize::from(format.channels);
        assert!(frames.abs_diff(441_000) <= 2, "{frames} frames");
        assert_eq!(samples % usize::from(format.channels), 0);
    }
}

#[test]
fn sound_is_complete_when_its_rate_changes() {
    let native = |name, rate| play(name, SoundFormat { rate, ..MONO }).sound_frames;
    let expected = native("rate_48.ac3", 48000) * 441 / 480 + native("rate_44.ac3", 44100);
    let frames = play("rate_change.ac3", MONO).sound_frames;

    assert!(frames.abs_diff(expected) <= 4, "{frames}, not {expected}");
}

#[test]
fn each_decoder_opens_once() {
    let gpu = Gpu::new().expect("a D3D11 device");
    let (mut media, _) = Media::open(&common::media("sync_1080p.mkv"), &Stop::default()).unwrap();

    assert!(media.open_audio(MONO));
    assert!(!media.open_audio(STEREO));
    assert_eq!(media.open_video(Some(&gpu.device)), Some(true));
    assert_eq!(media.open_video(Some(&gpu.device)), None);
    assert_eq!(media.open_video(None), None);
    // The first ones still work.
    assert!(matches!(media.next_picture(), Next::Data(_)));
    assert!(matches!(media.next_sound(), Next::Data(_)));
}

#[test]
fn a_format_that_the_card_refuses_half_way_goes_to_the_processor() {
    let played = play("format_change.ts", MONO);
    let count = played.pictures.len();

    assert!(!played.picture_failed);
    // 180, less the few that the card had not handed out at the change.
    assert!(count >= 170, "{count} pictures");
    assert!(!played.pictures[0].1, "starts on the card");
    assert!(played.pictures[count - 1].1, "ends on the processor");
    assert!(played.pictures[count - 1].0 > 5.5);
}

#[test]
fn a_stream_that_dies_does_not_stop_the_other() {
    let played = play("sound_dies.mkv", MONO);

    assert!(played.sound_failed);
    assert!(!played.picture_failed);
    assert_eq!(played.pictures.len(), 200);
}

#[test]
fn a_broken_first_picture_is_damage() {
    assert!(play("broken_first.mkv", MONO).damage > 0);
}

#[test]
fn a_picture_stream_that_gives_nothing_has_failed() {
    let played = play("broken_picture.mkv", MONO);

    assert!(played.picture_failed);
    assert!(played.pictures.is_empty());
    assert!(!played.sound_failed);
    assert!(played.sound_frames > 100_000);
}

/// The sound packets are tiny, so their bytes stay far below the limit of the queue.
#[test]
fn the_number_of_queued_packets_has_a_limit() {
    let (mut media, _) = Media::open(&common::media("many_packets.mkv"), &Stop::default()).unwrap();
    assert_eq!(media.open_video(None), Some(false));

    for _ in 0..300 {
        match media.next_picture() {
            Next::Data(_) => {}
            Next::Blocked => return,
            _ => break,
        }
    }

    panic!("the sound that nobody reads was queued without limit");
}
