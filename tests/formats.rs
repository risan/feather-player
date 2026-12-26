//! Our own FFmpeg must play what the full one plays that Feather started with. `formats.txt` lists
//! what that one had (BtbN, LGPL, n9.1-60), without these, which only an external library or the
//! network gives:
//! - codecs: AVS3 video, JPEG XL and SVG pictures, Japanese broadcast captions
//! - demuxers: game music, tracker modules, VapourSynth scripts, DASH, IMF, RTP, RTSP, SAP and SDP

use std::collections::HashSet;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;

// Links FFmpeg.
use feather_player as _;

/// The start of FFmpeg's AVCodecHWConfig.
#[repr(C)]
struct CardConfig {
    pixels: c_int,
    methods: c_int,
    device: c_int,
}

const D3D11VA: c_int = 7;

unsafe extern "C" {
    // A codec's description starts with its id.
    fn avcodec_descriptor_get_by_name(name: *const c_char) -> *const c_int;
    fn avcodec_find_decoder(id: c_int) -> *const c_void;
    fn avcodec_find_decoder_by_name(name: *const c_char) -> *const c_void;
    fn avcodec_get_hw_config(codec: *const c_void, index: c_int) -> *const CardConfig;
    fn av_parser_init(id: c_int) -> *mut c_void;
    fn av_parser_close(parser: *mut c_void);
    fn av_bsf_get_by_name(name: *const c_char) -> *const c_void;
    fn av_find_input_format(name: *const c_char) -> *const c_void;
    fn avcodec_license() -> *const c_char;
}

fn is_there(kind: &str, name: &str) -> bool {
    let name = CString::new(name).unwrap();
    let name = name.as_ptr();

    // SAFETY: `name` lives until the end, and every pointer that FFmpeg gives is checked first.
    unsafe {
        let codec = avcodec_descriptor_get_by_name(name);

        match kind {
            "codec" => !codec.is_null() && !avcodec_find_decoder(*codec).is_null(),
            "parser" => {
                let parser = if codec.is_null() {
                    ptr::null_mut()
                } else {
                    av_parser_init(*codec)
                };
                av_parser_close(parser);

                !parser.is_null()
            }
            "card" => {
                let decoder = avcodec_find_decoder_by_name(name);

                !decoder.is_null()
                    && (0..)
                        .map(|index| avcodec_get_hw_config(decoder, index))
                        .take_while(|config| !config.is_null())
                        .any(|config| (*config).device == D3D11VA)
            }
            "filter" => !av_bsf_get_by_name(name).is_null(),
            "demuxer" => !av_find_input_format(name).is_null(),
            _ => panic!("{kind} is no kind"),
        }
    }
}

#[test]
fn everything_that_the_full_ffmpeg_reads_is_there() {
    let list = include_str!("formats.txt");
    let missing: Vec<&str> = list
        .lines()
        .filter(|line| {
            let (kind, name) = line.split_once(' ').unwrap();

            !is_there(kind, name)
        })
        .collect();

    let kinds: HashSet<&str> = list
        .lines()
        .filter_map(|line| line.split(' ').next())
        .collect();
    assert_eq!(kinds.len(), 5, "a part of the list is gone");
    assert!(missing.is_empty(), "missing: {missing:#?}");
}

#[test]
fn ffmpeg_has_no_gpl_parts() {
    // SAFETY: a static text.
    let license = unsafe { CStr::from_ptr(avcodec_license()) };

    assert_eq!(license.to_str(), Ok("LGPL version 2.1 or later"));
}
