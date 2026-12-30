//! Safe wrapper of `native/media.c`.

use std::cell::Cell;
use std::ffi::{CString, c_char, c_void};
use std::mem::MaybeUninit;
use std::ops::Range;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::core::Interface;

use crate::chapters::{self, Chapter};
use crate::subtitle::{self, Image, ImagePart};
use crate::web::Stream;

mod ffi {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    pub struct FeatherMedia {
        _private: [u8; 0],
    }

    #[repr(C)]
    pub struct FeatherInfo {
        pub duration: f64,
        pub frame_duration: f64,
        pub has_video: i32,
        pub has_audio: i32,
        pub width: i32,
        pub height: i32,
    }

    #[repr(C)]
    pub struct FeatherPicture {
        pub frame: *mut c_void,
        pub texture: *mut c_void,
        pub slice: i32,
        pub pixels: *const u8,
        pub pitch: i32,
        pub columns: i32,
        pub rows: i32,
        pub left: i32,
        pub top: i32,
        pub width: i32,
        pub height: i32,
        pub ten_bit: i32,
        pub sar_num: i32,
        pub sar_den: i32,
        pub matrix: i32,
        pub full_range: i32,
        pub transfer: i32,
        pub top_left_chroma: i32,
        pub rotation: i32,
        pub interlaced: i32,
        pub key: i32,
        pub time: f64,
        pub duration: f64,
    }

    #[repr(C)]
    pub struct FeatherSound {
        pub samples: *const f32,
        pub count: i32,
        pub time: f64,
    }

    #[repr(C)]
    pub struct FeatherStream {
        pub kind: i32,
        pub text: i32,
        pub forced: i32,
        pub is_default: i32,
        pub channels: i32,
        pub sample_rate: i32,
        pub bits: i32,
        pub codec: *const c_char,
        pub language: [u8; 16],
        pub title: [u8; 256],
    }

    #[repr(C)]
    pub struct FeatherSubtitle {
        pub stream: i32,
        pub data: *const u8,
        pub size: i32,
        pub time: f64,
        pub duration: f64,
        pub pictures: i32,
        pub width: i32,
        pub height: i32,
    }

    #[repr(C)]
    pub struct FeatherSubtitlePicture {
        pub left: i32,
        pub top: i32,
        pub width: i32,
        pub height: i32,
        pub pixels: *const u8,
        pub pitch: i32,
        pub colours: *const u32,
    }

    #[repr(C)]
    pub struct FeatherChapter {
        pub start: f64,
        pub title: [u8; 256],
    }

    pub const SOUND: i32 = 1;
    pub const SUBTITLE: i32 = 2;
    pub const QUIT: i32 = 1;
    pub const SEEK: i32 = 2;

    #[repr(C)]
    pub struct FeatherReader {
        pub source: *const c_void,
        pub read: extern "C" fn(*const c_void, *mut u8, i32) -> i32,
        pub jump: extern "C" fn(*const c_void, i64),
        pub size: i64,
        pub jumps: i32,
    }

    unsafe extern "C" {
        pub fn feather_open(
            path: *const c_char,
            readers: *const FeatherReader,
            count: i32,
            check: extern "C" fn(*const c_void) -> i32,
            opaque: *const c_void,
            info: *mut FeatherInfo,
            error: *mut c_char,
            error_size: i32,
        ) -> *mut FeatherMedia;
        pub fn feather_close(media: *mut FeatherMedia);
        pub fn feather_stream(
            media: *const FeatherMedia,
            index: i32,
            stream: *mut FeatherStream,
        ) -> i32;
        pub fn feather_sound_stream(media: *const FeatherMedia) -> i32;
        pub fn feather_select_sound(media: *mut FeatherMedia, stream: i32) -> i32;
        pub fn feather_read_subtitles(media: *mut FeatherMedia);
        pub fn feather_read_ahead(media: *mut FeatherMedia, until: f64) -> i32;
        pub fn feather_next_subtitle(
            media: *mut FeatherMedia,
            subtitle: *mut FeatherSubtitle,
        ) -> i32;
        pub fn feather_select_pictures(media: *mut FeatherMedia, stream: i32) -> i32;
        pub fn feather_subtitle_picture(
            media: *const FeatherMedia,
            index: i32,
            picture: *mut FeatherSubtitlePicture,
        ) -> i32;
        pub fn feather_chapter(
            media: *const FeatherMedia,
            index: i32,
            chapter: *mut FeatherChapter,
        ) -> i32;
        pub fn feather_set_skip(media: *mut FeatherMedia, skip: i32);
        pub fn feather_duration(media: *const FeatherMedia) -> f64;
        pub fn feather_open_video(media: *mut FeatherMedia, d3d11_device: *mut c_void) -> i32;
        pub fn feather_open_audio(
            media: *mut FeatherMedia,
            rate: i32,
            channels: i32,
            channel_mask: u32,
        ) -> i32;
        pub fn feather_next_picture(media: *mut FeatherMedia, picture: *mut FeatherPicture) -> i32;
        pub fn feather_picture_free(frame: *mut c_void);
        pub fn feather_next_sound(media: *mut FeatherMedia, sound: *mut FeatherSound) -> i32;
        pub fn feather_tag(
            media: *const FeatherMedia,
            name: *const c_char,
            text: *mut c_char,
            size: i32,
        );
        pub fn feather_cover(media: *mut FeatherMedia, size: i32, pixels: *mut u8) -> i32;
        pub fn feather_set_speed(media: *mut FeatherMedia, speed: f64);
        pub fn feather_seek(media: *mut FeatherMedia, seconds: f64) -> i32;
        pub fn feather_aim(media: *mut FeatherMedia, seconds: f64);
        pub fn feather_damage(media: *const FeatherMedia) -> i32;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Info {
    /// Seconds, if the file says.
    pub duration: Option<f64>,
    pub frame_duration: f64,
    pub has_video: bool,
    pub has_audio: bool,
    /// The size to show the picture at.
    pub size: (u32, u32),
}

/// What a music window says about its file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// `Track::format` of the sound that plays, which the file's tags do not say.
    pub format: String,
}

fn format_text(codec: &str, sample_rate: i32, bits: i32) -> String {
    // The many kinds of plain samples share one name.
    let codec = match codec.starts_with("pcm_") {
        true => "PCM".into(),
        false => codec.to_uppercase(),
    };
    let mut text = codec;

    if sample_rate > 0 {
        text += &format!(" \u{b7} {} kHz", f64::from(sample_rate) / 1000.0);
    }

    if bits > 0 {
        text += &format!(" \u{b7} {bits}-bit");
    }

    text
}

/// A tag is text from the file, here up to a NUL: it is cut short, and shown on one line.
fn one_line(text: &[u8]) -> String {
    let text = text.split(|byte| *byte == 0).next().unwrap_or_default();

    String::from_utf8_lossy(text)
        .chars()
        .filter(|c| *c != '\u{fffd}')
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(200)
        .collect::<String>()
        .trim()
        .into()
}

/// A sound or subtitle track of a file.
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub stream: i32,
    /// A sound track; otherwise subtitles.
    pub sound: bool,
    /// Subtitles that are text, not pictures.
    pub text: bool,
    /// Flagged as forced or as the default.
    pub flagged: bool,
    pub language: String,
    pub title: String,
    pub codec: String,
    pub channels: i32,
    /// Such as "FLAC · 44.1 kHz · 16-bit".
    pub format: String,
}

/// A subtitle as the file holds it.
pub struct Subtitle<'a> {
    pub stream: i32,
    /// Of a text subtitle.
    pub data: &'a [u8],
    pub time: f64,
    /// 0 when the file does not say.
    pub duration: f64,
    /// Of a picture subtitle: what shows from now on. One without parts ends what showed before.
    pub image: Option<Image>,
}

/// The pictures that one subtitle can have: PGS allows two, and DVB some more.
const IMAGE_PARTS: i32 = 16;
/// The longest side of one, which every graphics card can take.
const IMAGE_SIDE: usize = 4096;

/// The rows and the columns of a picture that hold something to see. DVB and DVD often have a wide
/// transparent edge, which would only take memory. None when nothing can be seen.
fn visible_area<'a>(
    rows: impl Iterator<Item = &'a [u8]>,
    colours: &[u32],
) -> Option<(Range<usize>, Range<usize>)> {
    let seen = |number: &u8| colours[usize::from(*number)] >> 24 != 0;
    let mut area: Option<(Range<usize>, Range<usize>)> = None;

    for (line, row) in rows.enumerate() {
        let Some(first) = row.iter().position(seen) else {
            continue;
        };
        let end = row.iter().rposition(seen).unwrap_or(first) + 1;
        let (top, left, right) = area.take().map_or((line, first, end), |(lines, columns)| {
            (lines.start, columns.start.min(first), columns.end.max(end))
        });
        area = Some((top..line + 1, left..right));
    }

    area
}

/// A colour as Direct2D wants its bytes: blue, green, red and alpha, each times the alpha.
fn premultiplied(colour: u32) -> [u8; 4] {
    let [blue, green, red, alpha] = colour.to_le_bytes();
    let times = |part: u8| ((u32::from(part) * u32::from(alpha) + 127) / 255) as u8;

    [times(blue), times(green), times(red), alpha]
}

/// How much the picture decoder leaves out to keep up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Skip {
    #[default]
    Nothing,
    /// The pictures that no other one needs.
    NonReference,
    /// All but the key pictures.
    NonKey,
}

/// The format that sound is converted to.
#[derive(Clone, Copy, Debug)]
pub struct SoundFormat {
    pub rate: u32,
    pub channels: u16,
    pub channel_mask: u32,
}

pub enum Next<T> {
    Data(T),
    End,
    /// The queue of the other stream is full: read that stream first.
    Blocked,
    /// The stream cannot be decoded any further.
    Failed,
    /// Stopped by `Stop`. Nothing is lost.
    Interrupted,
}

impl<T> Next<T> {
    fn from_code(code: i32, data: impl FnOnce() -> T) -> Self {
        match code {
            0 => Next::Data(data()),
            1 => Next::End,
            2 => Next::Blocked,
            4 => Next::Interrupted,
            _ => Next::Failed,
        }
    }
}

/// Where the file is after a seek.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sought {
    There,
    /// The file cannot go to that place. It is read from its start again.
    AtStart,
    /// Nothing more can be read.
    Lost,
}

#[derive(Default)]
struct Flags {
    quit: AtomicBool,
    seek: AtomicBool,
    stalled: AtomicBool,
}

/// Stops the work on a file from another thread.
#[derive(Clone, Default)]
pub struct Stop(Arc<Flags>);

impl Stop {
    /// Ends everything, also a read of the file that is under way.
    pub fn quit(&self) {
        self.0.quit.store(true, Ordering::Release);
    }

    pub fn is_quit(&self) -> bool {
        self.0.quit.load(Ordering::Acquire)
    }

    /// The file is on the web, and what comes next is not there yet.
    pub fn is_stalled(&self) -> bool {
        self.0.stalled.load(Ordering::Acquire)
    }

    /// While set, decoding for the old position returns `Next::Interrupted`.
    pub fn set_seek_pending(&self, pending: bool) {
        self.0.seek.store(pending, Ordering::Release);
    }
}

extern "C" fn check(flags: *const c_void) -> i32 {
    // SAFETY: `flags` is the pointer to the Flags that the Media which calls this keeps alive.
    let flags = unsafe { &*flags.cast::<Flags>() };
    let mut reasons = 0;

    if flags.quit.load(Ordering::Acquire) {
        reasons |= ffi::QUIT;
    }

    if flags.seek.load(Ordering::Acquire) {
        reasons |= ffi::SEEK;
    }

    reasons
}

/// A file on the web that C reads through the two functions below.
struct Remote {
    stream: Stream,
    stop: Stop,
    /// A seek ends a wait for it. While the file is opened, it does not.
    playing: Cell<bool>,
}

extern "C" fn read(remote: *const c_void, data: *mut u8, size: i32) -> i32 {
    // SAFETY: `remote` is one that the Media which calls this keeps alive, and `data` has room for
    // `size` bytes.
    let (remote, bytes) = unsafe {
        (
            &*remote.cast::<Remote>(),
            std::slice::from_raw_parts_mut(data.cast::<MaybeUninit<u8>>(), size as usize),
        )
    };
    let flags = &remote.stop.0;
    flags
        .stalled
        .store(remote.stream.is_dry(), Ordering::Release);
    let read = remote.stream.read(bytes, || {
        remote.stop.is_quit() || (remote.playing.get() && flags.seek.load(Ordering::Acquire))
    });
    flags.stalled.store(false, Ordering::Release);

    read.map_or(-1, |count| count as i32)
}

extern "C" fn jump(remote: *const c_void, to: i64) {
    // SAFETY: as in `read`.
    let remote = unsafe { &*remote.cast::<Remote>() };
    remote.stream.jump(to as u64);
}

pub struct Media {
    raw: NonNull<ffi::FeatherMedia>,
    /// C holds pointers to them, so none is added or taken away.
    remotes: Vec<Remote>,
    /// C holds a pointer to its flags.
    _stop: Stop,
}

impl Media {
    pub fn open(path: &Path, stop: &Stop) -> Result<(Media, Info), String> {
        let path = path
            .to_str()
            .and_then(|path| CString::new(path).ok())
            .ok_or("The file name cannot be read")?;

        Media::open_any(Some(&path), Vec::new(), stop)
    }

    /// Opens a file on the web, or two when the sound of the first is separate.
    pub fn open_web(streams: Vec<Stream>, stop: &Stop) -> Result<(Media, Info), String> {
        let mut remotes = Vec::new();

        for stream in streams {
            stream.open(|| stop.is_quit())?;
            remotes.push(Remote {
                stream,
                stop: stop.clone(),
                playing: Cell::new(false),
            });
        }

        let (media, info) = Media::open_any(None, remotes, stop)?;

        media.remotes[0].stream.settle(info.has_video);

        Ok((media, info))
    }

    fn open_any(
        path: Option<&CString>,
        remotes: Vec<Remote>,
        stop: &Stop,
    ) -> Result<(Media, Info), String> {
        let readers: Vec<ffi::FeatherReader> = remotes
            .iter()
            .map(|remote| ffi::FeatherReader {
                source: (&raw const *remote).cast(),
                read,
                jump,
                size: remote.stream.size().map_or(-1, |size| size as i64),
                jumps: remote.stream.jumps().into(),
            })
            .collect();
        // SAFETY: FeatherInfo holds only numbers, for which zero is a valid value.
        let mut info: ffi::FeatherInfo = unsafe { std::mem::zeroed() };
        let mut error = [0 as c_char; 256];
        // SAFETY: `path` is null or NUL terminated, C copies the readers, whose sources live as long as
        // the Media, and `info` and `error` are writable for the given size.
        // The flags live as long as the Media, which keeps a clone of `stop`.
        let raw = unsafe {
            ffi::feather_open(
                path.map_or(std::ptr::null(), |path| path.as_ptr()),
                readers.as_ptr(),
                readers.len() as i32,
                check,
                Arc::as_ptr(&stop.0).cast(),
                &mut info,
                error.as_mut_ptr(),
                error.len() as i32,
            )
        };
        let Some(raw) = NonNull::new(raw) else {
            // SAFETY: feather_open writes a NUL terminated text into `error` when it returns NULL.
            let error = unsafe { std::ffi::CStr::from_ptr(error.as_ptr()) };
            let lost = remotes.iter().find_map(|remote| remote.stream.failed());

            return Err(lost.unwrap_or_else(|| error.to_string_lossy().into_owned()));
        };
        let info = Info {
            duration: (info.duration > 0.0).then_some(info.duration),
            frame_duration: info.frame_duration,
            has_video: info.has_video != 0,
            has_audio: info.has_audio != 0,
            size: (info.width.max(0) as u32, info.height.max(0) as u32),
        };

        let media = Media {
            raw,
            remotes,
            _stop: stop.clone(),
        };

        Ok((media, info))
    }

    /// Does what the next seek ends.
    fn play(&self, work: impl FnOnce(*mut ffi::FeatherMedia) -> i32) -> i32 {
        let playing = |now| {
            for remote in &self.remotes {
                remote.playing.set(now);
            }
        };

        playing(true);
        let code = work(self.raw.as_ptr());
        playing(false);

        code
    }

    /// Why nothing more comes from the web.
    pub fn lost(&self) -> Option<String> {
        self.remotes
            .iter()
            .find_map(|remote| remote.stream.failed())
    }

    /// Returns whether the graphics card decodes, or None when nothing can decode the picture.
    /// Call it once: later calls return None.
    /// `device` must have multithread protection on.
    pub fn open_video(&mut self, device: Option<&ID3D11Device>) -> Option<bool> {
        let device = device.map_or(std::ptr::null_mut(), |device| device.as_raw());
        // SAFETY: `raw` is open, and `device` is null or a live ID3D11Device that C adds a reference to.
        let result = unsafe { ffi::feather_open_video(self.raw.as_ptr(), device) };

        (result >= 0).then_some(result == 1)
    }

    /// Returns false when nothing can decode the sound. Call it once: later calls return false.
    pub fn open_audio(&mut self, format: SoundFormat) -> bool {
        // SAFETY: `raw` is open.
        let result = unsafe {
            ffi::feather_open_audio(
                self.raw.as_ptr(),
                format.rate as i32,
                i32::from(format.channels),
                format.channel_mask,
            )
        };

        result >= 0
    }

    fn tag(&self, name: &std::ffi::CStr) -> String {
        let mut text = [0_u8; 512];
        // SAFETY: `raw` is open, `name` is NUL terminated, and `text` is writable for its size.
        unsafe {
            ffi::feather_tag(
                self.raw.as_ptr(),
                name.as_ptr(),
                text.as_mut_ptr().cast(),
                text.len() as i32,
            )
        };

        one_line(&text)
    }

    /// Without `Tags::format`.
    pub fn tags(&self) -> Tags {
        Tags {
            title: self.tag(c"title"),
            artist: self.tag(c"artist"),
            album: self.tag(c"album"),
            format: String::new(),
        }
    }

    /// The sound and subtitle tracks, in the order of the file.
    pub fn tracks(&self) -> Vec<Track> {
        let mut tracks = Vec::new();

        for index in 0.. {
            // SAFETY: FeatherStream holds numbers, text and a pointer, for which zero is valid.
            let mut stream: ffi::FeatherStream = unsafe { std::mem::zeroed() };
            // SAFETY: `raw` is open and `stream` is writable.
            if unsafe { ffi::feather_stream(self.raw.as_ptr(), index, &mut stream) } == 0 {
                break;
            }

            if stream.kind != ffi::SOUND && stream.kind != ffi::SUBTITLE {
                continue;
            }

            // SAFETY: feather_stream sets `codec` to a static NUL terminated string.
            let codec = unsafe { std::ffi::CStr::from_ptr(stream.codec) }
                .to_string_lossy()
                .into_owned();

            tracks.push(Track {
                stream: index,
                sound: stream.kind == ffi::SOUND,
                text: stream.text != 0,
                flagged: stream.forced != 0 || stream.is_default != 0,
                language: one_line(&stream.language),
                title: one_line(&stream.title),
                channels: stream.channels,
                format: format_text(&codec, stream.sample_rate, stream.bits),
                codec,
            });
        }

        tracks
    }

    /// The stream that the sound comes from.
    pub fn sound_stream(&self) -> Option<i32> {
        // SAFETY: `raw` is open.
        let stream = unsafe { ffi::feather_sound_stream(self.raw.as_ptr()) };

        (stream >= 0).then_some(stream)
    }

    /// Takes the sound from another stream. Once the sound is open, seek before the next of it.
    /// Returns false when that stream cannot be decoded, and then nothing changes.
    pub fn select_sound(&mut self, stream: i32) -> bool {
        // SAFETY: `raw` is open.
        unsafe { ffi::feather_select_sound(self.raw.as_ptr(), stream) == 1 }
    }

    /// Keeps the text subtitles of all tracks as the file is read, for `next_subtitle`.
    pub fn read_subtitles(&mut self) {
        // SAFETY: `raw` is open.
        unsafe { ffi::feather_read_subtitles(self.raw.as_ptr()) };
    }

    /// Reads the file up to `until` seconds ahead of its packets, a few packets in a call. Returns
    /// true when there is more to read.
    pub fn read_ahead(&mut self, until: f64) -> bool {
        // SAFETY: `raw` is open.
        self.play(|raw| unsafe { ffi::feather_read_ahead(raw, until) }) == 1
    }

    /// Also reads one stream of picture subtitles, or none. They come from the next packets on, so
    /// seek to see what shows now. Returns false when that stream cannot be decoded.
    pub fn select_pictures(&mut self, stream: Option<i32>) -> bool {
        // SAFETY: `raw` is open.
        unsafe { ffi::feather_select_pictures(self.raw.as_ptr(), stream.unwrap_or(-1)) == 1 }
    }

    /// The pictures of the latest subtitle, copied and bounded: they come from the file.
    fn image(&self, subtitle: &ffi::FeatherSubtitle) -> Image {
        let mut image = Image {
            screen: (subtitle.width.max(1) as u32, subtitle.height.max(1) as u32),
            parts: Vec::new(),
        };
        // Some of what a track can keep is left for the colours.
        let mut room = subtitle::BYTES - subtitle::BYTES / 64;

        for index in 0..subtitle.pictures.min(IMAGE_PARTS) {
            // SAFETY: FeatherSubtitlePicture holds numbers and pointers, for which zero is valid.
            let mut part: ffi::FeatherSubtitlePicture = unsafe { std::mem::zeroed() };
            // SAFETY: `raw` is open and `part` is writable.
            let there =
                unsafe { ffi::feather_subtitle_picture(self.raw.as_ptr(), index, &mut part) } == 1;

            if !there {
                continue;
            }

            // SAFETY: C checked that `pixels` holds `height` rows of `width` bytes, `pitch` bytes
            // apart, and they stay until the next subtitle is taken.
            let row = |line: usize| unsafe {
                std::slice::from_raw_parts(
                    part.pixels.add(line * part.pitch as usize),
                    part.width as usize,
                )
            };
            // SAFETY: the decoders make a table of 256 colours for each picture.
            let colours = unsafe { std::slice::from_raw_parts(part.colours, 256) };
            let Some((lines, columns)) = visible_area((0..part.height as usize).map(row), colours)
            else {
                continue;
            };
            let size = lines.len() * columns.len();

            if size > room || lines.len() > IMAGE_SIDE || columns.len() > IMAGE_SIDE {
                continue;
            }

            room -= size;
            let mut pixels = Vec::with_capacity(size);

            for line in lines.clone() {
                pixels.extend_from_slice(&row(line)[columns.clone()]);
            }

            image.parts.push(ImagePart {
                left: part.left.saturating_add(columns.start as i32),
                top: part.top.saturating_add(lines.start as i32),
                width: columns.len() as u32,
                height: lines.len() as u32,
                pixels,
                colours: colours
                    .iter()
                    .map(|colour| premultiplied(*colour))
                    .collect(),
            });
        }

        image
    }

    /// The chapters of the file, in their order. A file with only one has none.
    pub fn chapters(&self) -> Vec<Chapter> {
        let mut found = Vec::new();

        for index in 0..chapters::MOST as i32 {
            let mut chapter = ffi::FeatherChapter {
                start: 0.0,
                title: [0; 256],
            };
            // SAFETY: `raw` is open and `chapter` is writable.
            if unsafe { ffi::feather_chapter(self.raw.as_ptr(), index, &mut chapter) } == 0 {
                break;
            }

            found.push(Chapter {
                start: chapter.start,
                name: one_line(&chapter.title),
            });
        }

        chapters::in_order(found, self.duration())
    }

    pub fn next_subtitle(&mut self) -> Option<Subtitle<'_>> {
        // SAFETY: FeatherSubtitle holds numbers and a pointer, for which zero is a valid value.
        let mut subtitle: ffi::FeatherSubtitle = unsafe { std::mem::zeroed() };
        // SAFETY: `raw` is open and `subtitle` is writable.
        if unsafe { ffi::feather_next_subtitle(self.raw.as_ptr(), &mut subtitle) } == 0 {
            return None;
        }

        let image = (subtitle.pictures >= 0).then(|| self.image(&subtitle));
        let data = match subtitle.data.is_null() {
            true => &[],
            // SAFETY: `data` holds `size` bytes until the next call on this media, which the borrow
            // of `self` forbids while the slice lives.
            false => unsafe {
                std::slice::from_raw_parts(subtitle.data, subtitle.size.max(0) as usize)
            },
        };

        Some(Subtitle {
            stream: subtitle.stream,
            data,
            time: subtitle.time,
            duration: subtitle.duration,
            image,
        })
    }

    /// How much the picture decoder leaves out from now on. A seek takes it back to nothing.
    pub fn set_skip(&mut self, skip: Skip) {
        // SAFETY: `raw` is open.
        unsafe { ffi::feather_set_skip(self.raw.as_ptr(), skip as i32) };
    }

    /// The length, which a jump of the timestamps changes.
    pub fn duration(&self) -> Option<f64> {
        // SAFETY: `raw` is open.
        let duration = unsafe { ffi::feather_duration(self.raw.as_ptr()) };

        (duration > 0.0).then_some(duration)
    }

    /// The cover as `size` rows of `size` BGRA pixels. It can be asked once: the file's own copy is
    /// freed.
    pub fn cover(&mut self, size: u32) -> Option<Vec<u8>> {
        let mut pixels = vec![0; size as usize * size as usize * 4];
        // SAFETY: `raw` is open, and `pixels` has the room for `size` squared pixels.
        let drawn =
            unsafe { ffi::feather_cover(self.raw.as_ptr(), size as i32, pixels.as_mut_ptr()) };

        (drawn == 1).then_some(pixels)
    }

    /// Takes effect at the next seek.
    pub fn set_speed(&mut self, speed: f64) {
        // SAFETY: `raw` is open.
        unsafe { ffi::feather_set_speed(self.raw.as_ptr(), speed) };
    }

    pub fn next_picture(&mut self) -> Next<Picture> {
        // SAFETY: FeatherPicture holds only numbers and pointers, for which zero is a valid value.
        let mut picture: ffi::FeatherPicture = unsafe { std::mem::zeroed() };
        // SAFETY: `raw` is open and `picture` is writable.
        let code = self.play(|raw| unsafe { ffi::feather_next_picture(raw, &mut picture) });

        Next::from_code(code, || Picture { raw: picture })
    }

    /// The samples are interleaved in the format given to `open_audio`.
    pub fn next_sound(&mut self) -> Next<Sound<'_>> {
        let mut sound = ffi::FeatherSound {
            samples: std::ptr::null(),
            count: 0,
            time: 0.0,
        };
        // SAFETY: `raw` is open and `sound` is writable.
        let code = self.play(|raw| unsafe { ffi::feather_next_sound(raw, &mut sound) });

        Next::from_code(code, || Sound {
            time: sound.time,
            // SAFETY: on success `samples` holds `count` floats until the next call on this media,
            // which the borrow of `self` forbids while the slice lives.
            samples: unsafe { std::slice::from_raw_parts(sound.samples, sound.count as usize) },
        })
    }

    pub fn seek(&mut self, seconds: f64) -> Sought {
        // SAFETY: `raw` is open.
        match self.play(|raw| unsafe { ffi::feather_seek(raw, seconds) }) {
            0 => Sought::There,
            1 => Sought::AtStart,
            _ => Sought::Lost,
        }
    }

    /// Says where playback goes on after a seek that went to the start.
    pub fn aim(&mut self, seconds: f64) {
        // SAFETY: `raw` is open.
        unsafe { ffi::feather_aim(self.raw.as_ptr(), seconds) };
    }

    /// The number of broken packets and pictures seen so far.
    pub fn damage(&self) -> u32 {
        // SAFETY: `raw` is open.
        unsafe { ffi::feather_damage(self.raw.as_ptr()) as u32 }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        // SAFETY: `raw` came from feather_open and is closed once, here.
        unsafe { ffi::feather_close(self.raw.as_ptr()) };
    }
}

// SAFETY: the C side keeps no thread local state, so a Media can move to another thread. It is not
// Sync: only its one owner calls into it.
unsafe impl Send for Media {}

pub struct Sound<'a> {
    pub time: f64,
    pub samples: &'a [f32],
}

/// Where the pixels of a picture are.
pub enum Pixels<'a> {
    /// A slice of a texture array on the graphics card.
    Texture {
        texture: &'a ID3D11Texture2D,
        slice: u32,
    },
    /// NV12 or P010 in memory: `rows` rows of Y, then `rows / 2` rows of UV, `pitch` bytes apart.
    Memory { data: *const u8, pitch: u32 },
}

pub struct Picture {
    raw: ffi::FeatherPicture,
}

impl Picture {
    pub fn time(&self) -> f64 {
        self.raw.time
    }

    /// Seconds that this picture lasts.
    pub fn duration(&self) -> f64 {
        self.raw.duration
    }

    /// The size of the texture that holds the picture.
    pub fn storage(&self) -> (u32, u32) {
        (self.raw.columns as u32, self.raw.rows as u32)
    }

    /// The visible part of it: left, top, width, height.
    pub fn visible(&self) -> (i32, i32, i32, i32) {
        (self.raw.left, self.raw.top, self.raw.width, self.raw.height)
    }

    /// The shape of one pixel.
    pub fn pixel_aspect(&self) -> f64 {
        f64::from(self.raw.sar_num) / f64::from(self.raw.sar_den)
    }

    pub fn ten_bit(&self) -> bool {
        self.raw.ten_bit != 0
    }

    /// 601, 709 or 2020.
    pub fn matrix(&self) -> i32 {
        self.raw.matrix
    }

    pub fn full_range(&self) -> bool {
        self.raw.full_range != 0
    }

    /// 0 SDR, 1 PQ, 2 HLG.
    pub fn transfer(&self) -> i32 {
        self.raw.transfer
    }

    pub fn top_left_chroma(&self) -> bool {
        self.raw.top_left_chroma != 0
    }

    /// Degrees to turn it clockwise to show it upright: 0, 90, 180 or 270.
    pub fn rotation(&self) -> u32 {
        self.raw.rotation as u32
    }

    /// Two fields, and whether the top one comes first.
    pub fn top_field_first(&self) -> Option<bool> {
        (self.raw.interlaced != 0).then_some(self.raw.interlaced == 1)
    }

    /// It needs no other picture to be decoded.
    pub fn key(&self) -> bool {
        self.raw.key != 0
    }

    pub fn pixels(&self) -> Pixels<'_> {
        // SAFETY: a non-null `texture` is the ID3D11Texture2D that `frame` keeps alive, and `frame`
        // lives as long as `self`.
        match unsafe { ID3D11Texture2D::from_raw_borrowed(&self.raw.texture) } {
            Some(texture) => Pixels::Texture {
                texture,
                slice: self.raw.slice as u32,
            },
            None => Pixels::Memory {
                data: self.raw.pixels,
                pitch: self.raw.pitch as u32,
            },
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: `frame` came from feather_next_picture and is freed once, here.
        unsafe { ffi::feather_picture_free(self.raw.frame) };
    }
}

// SAFETY: a picture owns references to its buffers, which FFmpeg counts atomically, and nothing
// changes them after it is handed out. So it can be read and freed on any thread.
unsafe impl Send for Picture {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_visible_part_of_a_subtitle_is_kept() {
        let mut colours = [0; 256];
        colours[1] = 0xff00_0000;
        // White, but transparent.
        colours[2] = 0x00ff_ffff;
        let area = |rows: &[[u8; 5]]| visible_area(rows.iter().map(|row| &row[..]), &colours);

        assert_eq!(area(&[[0, 2, 0, 2, 0]; 3]), None);
        assert_eq!(
            area(&[
                [0, 0, 2, 0, 0],
                [0, 0, 0, 1, 0],
                [2, 0, 0, 0, 0],
                [0, 1, 0, 0, 0],
                [0; 5]
            ]),
            Some((1..4, 1..4))
        );
    }

    #[test]
    fn the_format_line_names_what_the_file_says() {
        assert_eq!(
            format_text("flac", 44100, 16),
            "FLAC \u{b7} 44.1 kHz \u{b7} 16-bit"
        );
        assert_eq!(format_text("mp3", 48000, 0), "MP3 \u{b7} 48 kHz");
        assert_eq!(format_text("pcm_s24le", 0, 24), "PCM \u{b7} 24-bit");
    }

    #[test]
    fn a_tag_is_one_short_line() {
        assert_eq!(one_line(b" A\r\nB\t\xff \0C"), "A  B");
        assert_eq!(one_line(&[b'x'; 300]).len(), 200);
    }
}
