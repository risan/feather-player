//! Opening a file must open that one file and nothing else: a playlist that names another could
//! make Windows sign in to another computer.

mod common;

use common::pipe::{AT_ONCE, Pipe};
use feather_player::media::{Media, Stop};

/// Opens, and reads on as the player does, so that a demuxer that opens late is caught too.
fn open(path: &std::path::Path) -> Result<(), String> {
    let (mut media, info) = Media::open(path, &Stop::default())?;

    if info.has_video && media.open_video(None).is_some() {
        media.next_picture();
    }

    Ok(())
}

#[test]
fn a_playlist_is_not_opened() {
    // Each names a video that lies next to it.
    for name in ["names_hls.m3u8", "names_dash.mpd", "names_concat.mkv"] {
        let result = open(&common::media(name));
        assert!(result.is_err(), "{name} was read");
    }
}

#[test]
fn the_file_that_a_playlist_names_is_never_opened() {
    let second = std::fs::read(common::media("second.ts")).unwrap();
    let pipe = Pipe::serve(second, AT_ONCE, ".ts");
    let named = pipe.path.to_str().unwrap();
    let directory = std::env::temp_dir().join(format!("feather-safety-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();

    let hls = format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\n{named}\n#EXT-X-ENDLIST\n");
    let dash = std::fs::read_to_string(common::media("names_dash.mpd"))
        .unwrap()
        .replace("second.mp4", named);
    let concat = format!("ffconcat version 1.0\nfile '{named}'\n");

    for (name, text) in [("a.m3u8", hls), ("a.mpd", dash), ("a.ffconcat", concat)] {
        let path = directory.join(name);
        std::fs::write(&path, text).unwrap();
        assert!(open(&path).is_err(), "{name} was read");
        assert_eq!(pipe.readers(), 0, "{name} opened what it names");
    }

    std::fs::remove_dir_all(&directory).unwrap();
}
