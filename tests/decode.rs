//! AC1: the graphics card decodes H.264, HEVC 10-bit, VP9 and AV1, and the processor decodes other
//! formats. The files come from `scripts/make-media.sh`.

mod common;

use common::pipe::{AT_ONCE, Pipe};
use feather_player::media::{Media, Next, Pixels, Sought, SoundFormat, Stop};
use feather_player::video::Gpu;

fn decode(name: &str, on_the_card: bool, ten_bit: bool) {
    let gpu = Gpu::new(true).expect("a D3D11 device");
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

/// On the way to the place of a seek, pictures that nobody sees are left out. The last one up to that
/// place, which is shown there, and all that follow must be the same as without a seek.
#[test]
fn a_seek_leaves_out_only_pictures_that_nobody_sees() {
    let gpu = Gpu::new(true).expect("a D3D11 device");

    // The second one has no picture from 3 to 9 seconds.
    for (name, targets) in [
        ("h264_1080p.mkv", [1.0, 3.99, 5.5, 19.99]),
        ("gap.mkv", [2.5, 5.0, 8.99, 11.99]),
    ] {
        let (mut media, _) = Media::open(&common::media(name), &Stop::default()).unwrap();
        assert_eq!(media.open_video(Some(&gpu.device)), Some(true));
        let rest = |media: &mut Media| {
            let mut times = Vec::new();

            loop {
                match media.next_picture() {
                    Next::Data(picture) => times.push(picture.time()),
                    Next::End => return times,
                    _ => panic!("{name} does not come to its end"),
                }
            }
        };
        let seen = |times: &[f64], target| {
            let first = times.iter().rposition(|time| *time <= target).unwrap();

            times[first..].to_vec()
        };
        let all = rest(&mut media);
        let mut left_out = 0;

        for target in targets {
            assert_eq!(media.seek(target), Sought::There);
            let times = rest(&mut media);
            assert_eq!(
                seen(&times, target),
                seen(&all, target),
                "{name} at {target}"
            );
            let before = |times: &[f64]| times.len() - seen(times, target).len();
            let from_key = all.iter().filter(|time| **time >= times[0]).count();
            left_out += before(&all) - (all.len() - from_key) - before(&times);
        }

        assert!(left_out > 0, "{name}: nothing was left out");
    }
}

#[test]
fn mpeg4_on_the_processor() {
    decode("mpeg4.avi", false, false);
}

#[test]
fn h264_10_bit_on_the_processor() {
    decode("h264_10bit.mkv", false, true);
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
        "Feather Player cannot find this file. It may have been moved or deleted"
    );
    assert_eq!(
        why(nowhere.parent().unwrap()),
        "Feather Player may not open this file. You may lack permission, or another program uses it"
    );
    assert_eq!(
        why(&common::media("broken_noise.mkv")),
        "This file is damaged, or it is not a video or music file"
    );
    assert_eq!(
        why(&common::media("names_hls.m3u8")),
        "Feather Player does not play this kind of file"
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
    assert_eq!(media.tracks()[0].format, "FLAC \u{b7} 48 kHz \u{b7} 16-bit");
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
    sound_times: Vec<f64>,
    picture_failed: bool,
    sound_failed: bool,
    damage: u32,
}

/// Reads both streams side by side, as the player does.
fn play(name: &str, format: SoundFormat) -> Played {
    let gpu = Gpu::new(true).expect("a D3D11 device");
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
                        played.sound_times.push(sound.time);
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
    let gpu = Gpu::new(true).expect("a D3D11 device");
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

/// The size is the one to show the picture at, with its turn and the shape of its pixels.
#[test]
fn a_picture_says_its_turn_and_its_size() {
    let gpu = Gpu::new(true).expect("a D3D11 device");

    for (name, turn, size) in [
        ("band_left.mp4", 0, (640, 360)),
        ("turn_90.mp4", 90, (360, 640)),
        ("turn_180.mp4", 180, (640, 360)),
        ("turn_270.mp4", 270, (360, 640)),
        ("anamorphic.mkv", 0, (853, 480)),
    ] {
        let (mut media, info) = Media::open(&common::media(name), &Stop::default()).unwrap();
        assert_eq!(info.size, size, "{name}");
        assert!(media.open_video(Some(&gpu.device)).is_some());

        let Next::Data(picture) = media.next_picture() else {
            panic!("{name}: no picture");
        };
        assert_eq!(picture.rotation(), turn, "{name}");
    }
}

#[test]
fn an_interlaced_picture_says_which_field_is_first() {
    let gpu = Gpu::new(true).expect("a D3D11 device");

    for (name, fields) in [("interlaced.mkv", Some(true)), ("h264_1080p.mkv", None)] {
        let (mut media, _) = Media::open(&common::media(name), &Stop::default()).unwrap();
        assert!(media.open_video(Some(&gpu.device)).is_some());

        let Next::Data(picture) = media.next_picture() else {
            panic!("{name}: no picture");
        };
        assert_eq!(picture.top_field_first(), fields, "{name}");
    }
}

/// Two parts of 6 s that were joined, with times that jump by 100 s between them. At the join, the
/// parts overlap by a frame or so.
#[test]
fn a_jump_of_the_timestamps_is_taken_out() {
    for name in ["jump_forward.ts", "jump_back.ts"] {
        let played = play(name, MONO);
        let pictures: Vec<f64> = played.pictures.iter().map(|picture| picture.0).collect();

        for times in [&pictures, &played.sound_times] {
            let broken = times
                .windows(2)
                .find(|pair| !(-0.05..1.0).contains(&(pair[1] - pair[0])));

            assert_eq!(broken, None, "{name}");
            assert!((11.5..13.0).contains(times.last().unwrap()), "{name}");
        }

        assert!(pictures.len() >= 355, "{name}: {}", pictures.len());
        assert!(played.sound_frames > 44100 * 11, "{name}");
    }
}

/// Three parts of 6 s, whose times jump by 100 s twice. Once the joins were read, a place after one
/// of them is found again.
#[test]
fn a_seek_passes_the_joins_that_were_read() {
    let (mut media, _) = Media::open(&common::media("jump_twice.ts"), &Stop::default()).unwrap();
    assert_eq!(media.open_video(None), Some(false));
    assert!(media.open_audio(MONO));

    while let Next::Data(_) = media.next_picture() {}

    while let Next::Data(_) = media.next_sound() {}

    for target in [2.0, 9.0, 15.0, 3.0, 16.0] {
        assert_eq!(media.seek(target), Sought::There);
        // What comes first is at the key picture before the place, or the one after it.
        let near = target - 2.5..target + 1.2;

        let Next::Data(picture) = media.next_picture() else {
            panic!("no picture at {target}");
        };
        assert!(
            near.contains(&picture.time()),
            "{target}: {}",
            picture.time()
        );
        let Next::Data(sound) = media.next_sound() else {
            panic!("no sound at {target}");
        };
        assert!(near.contains(&sound.time), "{target}: {}", sound.time);
    }
}

#[test]
fn subtitles_are_read_ahead_of_the_sound() {
    let name = "drive/Film/Evening ferry.mkv";
    let (mut media, _) = Media::open(&common::media(name), &Stop::default()).unwrap();
    media.read_subtitles();
    assert!(media.open_audio(MONO));

    while media.read_ahead(25.0) {}

    let mut latest: f64 = 0.0;

    while let Some(subtitle) = media.next_subtitle() {
        latest = latest.max(subtitle.time);
    }

    assert_eq!(latest, 20.0);
    // The sound that was read ahead still comes from the start.
    let Next::Data(sound) = media.next_sound() else {
        panic!("no sound");
    };
    assert!(sound.time < 1.0, "{}", sound.time);
}

/// 200 subtitles of 32 kB each are more than may wait to be taken.
#[test]
fn the_subtitles_that_wait_have_a_limit_of_bytes() {
    let (mut media, _) = Media::open(&common::media("hostile_cues.mkv"), &Stop::default()).unwrap();
    media.read_subtitles();
    assert!(media.open_audio(MONO));

    loop {
        let Next::Data(sound) = media.next_sound() else {
            panic!("no sound");
        };

        if sound.time > 2.0 {
            break;
        }
    }

    let mut bytes = 0;
    let mut latest: f64 = 0.0;

    while let Some(subtitle) = media.next_subtitle() {
        bytes += subtitle.data.len();
        latest = latest.max(subtitle.time);
    }

    assert!((2 << 20..=4 << 20).contains(&bytes), "{bytes}");
    // The newest are the ones that stay.
    assert!((latest - 0.199).abs() < 0.001, "{latest}");
}

#[test]
fn the_tracks_of_a_file_are_listed_and_their_subtitles_read() {
    let name = "drive/Film/Evening ferry.mkv";
    let (mut media, _) = Media::open(&common::media(name), &Stop::default()).unwrap();
    let tracks = media.tracks();
    let listed: Vec<(bool, bool, &str, &str)> = tracks
        .iter()
        .map(|track| {
            let language = track.language.as_str();

            (track.sound, track.text, language, track.title.as_str())
        })
        .collect();
    assert_eq!(
        listed,
        [
            (true, false, "eng", ""),
            (true, false, "deu", "Commentary"),
            (false, true, "eng", ""),
            (false, true, "deu", "Signs"),
            (false, true, "fra", ""),
            (false, false, "jpn", ""),
        ]
    );
    assert!(tracks.iter().all(|track| !track.flagged));

    media.read_subtitles();
    assert!(media.open_audio(MONO));
    let mut said = Vec::new();

    for _ in 0..20 {
        let Next::Data(sound) = media.next_sound() else {
            panic!("no sound of the first track");
        };
        assert!(sound.samples.iter().all(|sample| sample.abs() < 0.0001));

        while let Some(subtitle) = media.next_subtitle() {
            let words = String::from_utf8_lossy(subtitle.data).into_owned();
            assert_eq!(subtitle.duration, 10.0, "{words}");
            said.push((subtitle.stream, words));
        }
    }

    for (track, words) in [(2, "English 1"), (3, "Signs 1"), (4, "French 1")] {
        let stream = tracks[track].stream;

        assert!(
            said.iter()
                .any(|said| said.0 == stream && said.1.contains(words)),
            "{words}: {said:?}"
        );
    }

    let second = tracks[1].stream;
    assert!(media.select_sound(second));
    assert_eq!(media.sound_stream(), Some(second));
    assert_eq!(media.seek(20.0), Sought::There);
    // The sound starts at the key picture before the place, and the player cuts it there.
    let Next::Data(sound) = media.next_sound() else {
        panic!("no sound of the second track");
    };
    assert!((10.0..=20.0).contains(&sound.time), "{}", sound.time);

    // The second track is a level that the first does not have.
    for _ in 0..3 {
        assert!(matches!(media.next_sound(), Next::Data(_)));
    }

    let Next::Data(sound) = media.next_sound() else {
        panic!("no more sound of the second track");
    };
    let level = |sample: &f32| (0.0005..0.002).contains(sample);
    assert!(
        sound.samples.iter().all(level),
        "{:?}",
        sound.samples.first()
    );
}

#[test]
fn the_subtitles_of_an_mp4_are_read() {
    let (mut media, _) = Media::open(&common::media("mov_text.mp4"), &Stop::default()).unwrap();
    let tracks = media.tracks();
    assert!(
        tracks
            .iter()
            .any(|track| track.text && track.codec == "mov_text")
    );

    media.read_subtitles();
    assert!(media.open_audio(MONO));

    for _ in 0..50 {
        assert!(matches!(media.next_sound(), Next::Data(_)));

        if let Some(subtitle) = media.next_subtitle() {
            assert!(String::from_utf8_lossy(subtitle.data).contains("English 1"));
            return;
        }
    }

    panic!("no subtitles");
}

/// Reads the film through its sound, and returns what the picture subtitles of `stream` show: when it
/// starts, how long it says it lasts, its screen, and the place and the size of its first part.
type Shows = (f64, f64, (u32, u32), Option<(i32, i32, u32, u32)>);

fn shows(media: &mut Media, stream: i32) -> Vec<Shows> {
    let mut found = Vec::new();

    while let Next::Data(_) = media.next_sound() {
        while let Some(subtitle) = media.next_subtitle() {
            assert_eq!(subtitle.stream, stream);
            let Some(image) = subtitle.image else {
                continue;
            };
            let first = image.parts.first().map(|part| {
                // A white box with a black edge.
                let colour = |across: u32, down: u32| {
                    part.colours[usize::from(part.pixels[(down * part.width + across) as usize])]
                };
                assert_eq!(colour(2, 2)[3], 255);
                assert!(colour(2, 2)[0] < 20 && colour(300, 40)[0] > 230);

                (part.left, part.top, part.width, part.height)
            });
            found.push((
                (subtitle.time * 10.0).round() / 10.0,
                (subtitle.duration * 10.0).round() / 10.0,
                image.screen,
                first,
            ));
        }
    }

    found
}

#[test]
fn the_picture_subtitles_of_a_film_are_read_when_one_is_chosen() {
    let (mut media, _) = Media::open(&common::media("pictures.mkv"), &Stop::default()).unwrap();
    media.read_subtitles();
    assert!(media.open_audio(MONO));
    let streams: Vec<i32> = media.tracks()[1..].iter().map(|one| one.stream).collect();
    let screen = (1920, 1080);
    let place = Some((660, 960, 600, 80));
    // The picture and nothing else is kept when none is chosen, and other streams are no choice.
    assert!(!media.select_pictures(Some(0)) && !media.select_pictures(Some(99)));
    assert_eq!(shows(&mut media, -1), []);

    assert_eq!(media.seek(0.0), Sought::There);
    assert!(media.select_pictures(Some(streams[0])));
    let blu_ray = shows(&mut media, streams[0]);
    assert_eq!(
        blu_ray,
        [
            (0.0, 0.0, screen, None),
            (2.0, 0.0, screen, place),
            (4.0, 0.0, screen, None),
            (6.0, 0.0, screen, place),
            (8.0, 0.0, screen, place),
            (9.0, 0.0, screen, None),
            (21.0, 0.0, screen, place),
            (25.0, 0.0, screen, None),
        ]
    );

    for stream in &streams[1..] {
        assert_eq!(media.seek(0.0), Sought::There);
        assert!(media.select_pictures(Some(*stream)));
        let shown = shows(&mut media, *stream);
        let starts: Vec<f64> = shown
            .iter()
            .filter(|one| one.3.is_some())
            .map(|one| one.0)
            .collect();
        assert_eq!(starts, [2.0, 6.0, 8.0, 21.0], "{shown:?}");
        assert!(shown.iter().all(|one| one.2 == screen), "{shown:?}");
    }

    // From the middle of the file, and then none again.
    assert_eq!(media.seek(20.0), Sought::There);
    assert!(media.select_pictures(Some(streams[0])));
    assert_eq!(shows(&mut media, streams[0]), blu_ray[6..]);
    assert_eq!(media.seek(20.0), Sought::There);
    assert!(media.select_pictures(None));
    assert_eq!(shows(&mut media, -1), []);
}

#[test]
fn the_subtitles_of_a_dvd_are_for_a_whole_screen() {
    for (name, screen) in [
        ("half_size_288.vob", (720, 576)),
        ("half_size_240.vob", (720, 480)),
    ] {
        let (mut media, _) = Media::open(&common::media(name), &Stop::default()).unwrap();
        media.read_subtitles();
        assert!(media.open_audio(MONO));
        let tracks = media.tracks();
        assert!(media.select_pictures(Some(tracks.last().unwrap().stream)));
        let mut screens = Vec::new();

        while let Next::Data(_) = media.next_sound() {
            while let Some(subtitle) = media.next_subtitle() {
                screens.extend(subtitle.image.map(|image| image.screen));
            }
        }

        assert_eq!(screens, [screen; 3], "{name}");
    }
}

#[test]
fn the_chapters_of_a_film_are_listed() {
    let open = |name: &str| Media::open(&common::media(name), &Stop::default()).unwrap();
    let (media, _) = open("pictures.mkv");
    let chapters: Vec<(f64, String)> = media
        .chapters()
        .into_iter()
        .map(|chapter| (chapter.start, chapter.name))
        .collect();

    let expected = [
        (0.0, "Harbour"),
        (10.0, "Chapter 2"),
        (20.0, "Bridge & lake"),
    ];
    assert_eq!(
        chapters,
        expected.map(|(start, name)| (start, name.to_owned()))
    );
    assert!(open("h264_1080p.mkv").0.chapters().is_empty());
}
