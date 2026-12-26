//! Work on a file must stop when it is told to, also while the file is still being looked at.

mod common;

use std::time::{Duration, Instant};

use common::pipe::{AT_ONCE, Flow, Pipe};
use feather_player::media::{Media, Next, Sought, SoundFormat, Stop};
use feather_player::video::Gpu;

#[test]
fn a_file_that_trickles_in_can_be_closed_while_it_is_probed() {
    let data = std::fs::read(common::media("sync_1080p.mkv")).unwrap();
    let flow = Flow {
        chunk: 200,
        pause: Duration::from_millis(10),
        hang: false,
    };
    let pipe = Pipe::serve(data, flow, ".mkv");
    let stop = Stop::default();
    let (path, theirs) = (pipe.path.clone(), stop.clone());
    let (done, result) = std::sync::mpsc::channel();

    std::thread::spawn(move || done.send(Media::open(&path, &theirs).map(|_| ())));
    std::thread::sleep(Duration::from_millis(500));
    assert!(result.try_recv().is_err(), "opened too soon to test");

    let told = Instant::now();
    stop.quit();
    let result = result
        .recv_timeout(Duration::from_secs(5))
        .expect("open goes on");

    assert!(
        told.elapsed() < Duration::from_millis(500),
        "{:?}",
        told.elapsed()
    );
    assert!(result.is_err());
}

#[test]
fn a_waiting_seek_cuts_decoding_short() {
    let stop = Stop::default();
    let (mut media, _) = Media::open(&common::media("sync_1080p.mkv"), &stop).unwrap();
    assert_eq!(media.open_video(None), Some(false));
    assert!(media.open_audio(SoundFormat {
        rate: 48000,
        channels: 2,
        channel_mask: 0,
    }));

    stop.set_seek_pending(true);
    assert!(matches!(media.next_picture(), Next::Interrupted));
    assert!(matches!(media.next_sound(), Next::Interrupted));

    stop.set_seek_pending(false);
    assert!(matches!(media.next_picture(), Next::Data(_)));
    assert!(matches!(media.next_sound(), Next::Data(_)));
}

#[test]
fn a_file_that_cannot_go_back_is_read_from_its_start() {
    let data = std::fs::read(common::media("h264_1080p.mkv")).unwrap();
    let pipe = Pipe::serve(data, AT_ONCE, ".mkv");
    let (mut media, _) = Media::open(&pipe.path, &Stop::default()).unwrap();
    assert_eq!(media.open_video(None), Some(false));
    let mut next = || match media.next_picture() {
        Next::Data(picture) => picture.time(),
        _ => panic!("no picture"),
    };
    let first = next();

    for _ in 0..200 {
        next();
    }

    let time = next();
    assert!(time > 3.0);

    assert_eq!(media.seek(1.0), Sought::AtStart);
    let Next::Data(picture) = media.next_picture() else {
        panic!("no picture after the failed seek");
    };
    assert_eq!(picture.time(), first);
    assert_eq!(pipe.readers(), 2);
}

/// The graphics card refuses this file after it has read some of it.
#[test]
fn a_refused_file_that_cannot_rewind_is_opened_again() {
    let data = std::fs::read(common::media("h264_10bit.mkv")).unwrap();
    let pipe = Pipe::serve(data, AT_ONCE, ".mkv");
    let gpu = Gpu::new(true).expect("a D3D11 device");
    let (mut media, _) = Media::open(&pipe.path, &Stop::default()).unwrap();

    assert_eq!(media.open_video(Some(&gpu.device)), Some(false));
    let Next::Data(picture) = media.next_picture() else {
        panic!("no picture");
    };
    assert!(picture.time() < 0.001, "starts at {}", picture.time());
    assert_eq!(pipe.readers(), 2);
    assert_eq!(media.damage(), 0);
}
