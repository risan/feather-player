//! AC1: the graphics card decodes H.264, HEVC 10-bit, VP9 and AV1, and the processor decodes other
//! formats. The files come from `scripts/make-media.sh`.

mod common;

use wren::media::{Media, Next, Pixels, SoundFormat};
use wren::video::Gpu;

fn decode(name: &str, on_the_card: bool, ten_bit: bool) {
    let gpu = Gpu::new().expect("a D3D11 device");
    let (mut media, info) = Media::open(&common::media(name)).unwrap();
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
    let (_, info) = Media::open(&common::media("music.mp3")).unwrap();
    assert!(!info.has_video);
    assert!(info.has_audio);
}

/// The sync test trusts these times, so check them against sound whose place is known.
#[test]
fn sound_keeps_its_place_in_time() {
    let format = SoundFormat {
        rate: 44100,
        channels: 1,
        channel_mask: 0,
    };
    let (mut media, _) = Media::open(&common::media("onset.mkv")).unwrap();
    assert!(media.open_audio(format));

    for start in [0.0, 3.0] {
        media.seek(start);

        loop {
            let Next::Data(sound) = media.next_sound(format.channels) else {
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
