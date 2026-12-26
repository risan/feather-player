//! Safe wrapper of `native/media.c`.

use std::ffi::{CString, c_char, c_void};
use std::marker::PhantomData;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::core::Interface;

mod ffi {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    pub struct WrenMedia {
        _private: [u8; 0],
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct WrenInfo {
        pub duration: f64,
        pub frame_duration: f64,
        pub has_video: i32,
        pub has_audio: i32,
    }

    #[repr(C)]
    pub struct WrenPicture {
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
        pub time: f64,
        pub duration: f64,
    }

    #[repr(C)]
    pub struct WrenSound {
        pub samples: *const f32,
        pub count: i32,
        pub time: f64,
    }

    pub const QUIT: i32 = 1;
    pub const SEEK: i32 = 2;

    unsafe extern "C" {
        pub fn wren_open(
            path: *const c_char,
            check: extern "C" fn(*const c_void) -> i32,
            opaque: *const c_void,
            info: *mut WrenInfo,
            error: *mut c_char,
            error_size: i32,
        ) -> *mut WrenMedia;
        pub fn wren_close(media: *mut WrenMedia);
        pub fn wren_open_video(media: *mut WrenMedia, d3d11_device: *mut c_void) -> i32;
        pub fn wren_open_audio(
            media: *mut WrenMedia,
            rate: i32,
            channels: i32,
            channel_mask: u32,
        ) -> i32;
        pub fn wren_next_picture(media: *mut WrenMedia, picture: *mut WrenPicture) -> i32;
        pub fn wren_picture_free(frame: *mut c_void);
        pub fn wren_next_sound(media: *mut WrenMedia, sound: *mut WrenSound) -> i32;
        pub fn wren_seek(media: *mut WrenMedia, seconds: f64) -> i32;
        pub fn wren_damage(media: *const WrenMedia) -> i32;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Info {
    /// Seconds, if the file says.
    pub duration: Option<f64>,
    pub frame_duration: f64,
    pub has_video: bool,
    pub has_audio: bool,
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
}

/// Stops the work on a file from another thread.
#[derive(Clone, Default)]
pub struct Stop(Arc<Flags>);

impl Stop {
    /// Ends everything, also a read of the file that is under way.
    pub fn quit(&self) {
        self.0.quit.store(true, Ordering::Release);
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

pub struct Media {
    raw: NonNull<ffi::WrenMedia>,
    /// C holds a pointer to its flags.
    _stop: Stop,
}

impl Media {
    pub fn open(path: &Path, stop: &Stop) -> Result<(Media, Info), String> {
        let path = path
            .to_str()
            .and_then(|path| CString::new(path).ok())
            .ok_or("The file name cannot be read")?;
        let mut info = ffi::WrenInfo::default();
        let mut error = [0 as c_char; 256];
        // SAFETY: `path` is NUL terminated, and `info` and `error` are writable for the given size.
        // The flags live as long as the Media, which keeps a clone of `stop`.
        let raw = unsafe {
            ffi::wren_open(
                path.as_ptr(),
                check,
                Arc::as_ptr(&stop.0).cast(),
                &mut info,
                error.as_mut_ptr(),
                error.len() as i32,
            )
        };
        let Some(raw) = NonNull::new(raw) else {
            // SAFETY: wren_open writes a NUL terminated text into `error` when it returns NULL.
            let error = unsafe { std::ffi::CStr::from_ptr(error.as_ptr()) };
            return Err(error.to_string_lossy().into_owned());
        };
        let info = Info {
            duration: (info.duration > 0.0).then_some(info.duration),
            frame_duration: info.frame_duration,
            has_video: info.has_video != 0,
            has_audio: info.has_audio != 0,
        };

        let media = Media {
            raw,
            _stop: stop.clone(),
        };

        Ok((media, info))
    }

    /// Returns whether the graphics card decodes, or None when nothing can decode the picture.
    /// Call it once: later calls return None.
    /// `device` must have multithread protection on.
    pub fn open_video(&mut self, device: Option<&ID3D11Device>) -> Option<bool> {
        let device = device.map_or(std::ptr::null_mut(), |device| device.as_raw());
        // SAFETY: `raw` is open, and `device` is null or a live ID3D11Device that C adds a reference to.
        let result = unsafe { ffi::wren_open_video(self.raw.as_ptr(), device) };

        (result >= 0).then_some(result == 1)
    }

    /// Returns false when nothing can decode the sound. Call it once: later calls return false.
    pub fn open_audio(&mut self, format: SoundFormat) -> bool {
        // SAFETY: `raw` is open.
        let result = unsafe {
            ffi::wren_open_audio(
                self.raw.as_ptr(),
                format.rate as i32,
                i32::from(format.channels),
                format.channel_mask,
            )
        };

        result >= 0
    }

    pub fn next_picture(&mut self) -> Next<Picture> {
        // SAFETY: WrenPicture holds only numbers and pointers, for which zero is a valid value.
        let mut picture: ffi::WrenPicture = unsafe { std::mem::zeroed() };
        // SAFETY: `raw` is open and `picture` is writable.
        let code = unsafe { ffi::wren_next_picture(self.raw.as_ptr(), &mut picture) };

        Next::from_code(code, || Picture { raw: picture })
    }

    /// The samples are interleaved in the format given to `open_audio`.
    pub fn next_sound(&mut self) -> Next<Sound<'_>> {
        let mut sound = ffi::WrenSound {
            samples: std::ptr::null(),
            count: 0,
            time: 0.0,
        };
        // SAFETY: `raw` is open and `sound` is writable.
        let code = unsafe { ffi::wren_next_sound(self.raw.as_ptr(), &mut sound) };

        Next::from_code(code, || Sound {
            time: sound.time,
            // SAFETY: on success `samples` holds `count` floats until the next call on this media,
            // which the borrow of `self` forbids while the slice lives.
            samples: unsafe { std::slice::from_raw_parts(sound.samples, sound.count as usize) },
            _media: PhantomData,
        })
    }

    pub fn seek(&mut self, seconds: f64) -> Sought {
        // SAFETY: `raw` is open.
        match unsafe { ffi::wren_seek(self.raw.as_ptr(), seconds) } {
            0 => Sought::There,
            1 => Sought::AtStart,
            _ => Sought::Lost,
        }
    }

    /// The number of broken packets and pictures seen so far.
    pub fn damage(&self) -> u32 {
        // SAFETY: `raw` is open.
        unsafe { ffi::wren_damage(self.raw.as_ptr()) as u32 }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        // SAFETY: `raw` came from wren_open and is closed once, here.
        unsafe { ffi::wren_close(self.raw.as_ptr()) };
    }
}

// SAFETY: the C side keeps no thread local state, so a Media can move to another thread. It is not
// Sync: only its one owner calls into it.
unsafe impl Send for Media {}

pub struct Sound<'a> {
    pub time: f64,
    pub samples: &'a [f32],
    _media: PhantomData<&'a Media>,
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
    raw: ffi::WrenPicture,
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
        // SAFETY: `frame` came from wren_next_picture and is freed once, here.
        unsafe { ffi::wren_picture_free(self.raw.frame) };
    }
}

// SAFETY: a picture owns references to its buffers, which FFmpeg counts atomically, and nothing
// changes them after it is handed out. So it can be read and freed on any thread.
unsafe impl Send for Picture {}
