//! The media controls of Windows: the panel that comes with the volume keys and in the quick settings,
//! which shows what plays, and the media keys, which reach Feather through it also while another
//! program has the focus.

use std::sync::Arc;

use windows::Foundation::TypedEventHandler;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::STREAM_SEEK_SET;
use windows::Win32::System::WinRT::{
    BSOS_DEFAULT, CreateRandomAccessStreamOverStream, ISystemMediaTransportControlsInterop,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{Error, HSTRING, Ref, Result, factory};

use crate::media::Tags;

/// What the panel shows and offers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub playing: bool,
    /// There is a next file.
    pub next: bool,
    pub about: About,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub video: bool,
    /// The name of the file, for when it has no title.
    pub name: String,
    pub tags: Arc<Tags>,
    /// Rows of BGRA pixels, as high as they are wide.
    pub cover: Option<Arc<Vec<u8>>>,
}

pub struct Overlay {
    /// None when this Windows has none.
    controls: Option<SystemMediaTransportControls>,
    /// What was last told to Windows. None while the panel does not show Feather.
    told: Option<Now>,
    /// Windows took all of it.
    whole: bool,
}

/// The head of a BMP file, which needs no encoder: only the pixels follow it.
fn bitmap_head(pixels: &[u8]) -> Vec<u8> {
    const LENGTH: u32 = 14 + 40;
    let side = (pixels.len() / 4).isqrt() as i32;
    let mut head = Vec::with_capacity(LENGTH as usize);
    head.extend(b"BM");
    head.extend((LENGTH + pixels.len() as u32).to_le_bytes());
    head.extend(0_u32.to_le_bytes());
    head.extend(LENGTH.to_le_bytes());
    head.extend(40_u32.to_le_bytes());
    head.extend(side.to_le_bytes());
    // The first row is the top one.
    head.extend((-side).to_le_bytes());
    head.extend(1_u16.to_le_bytes());
    head.extend(32_u16.to_le_bytes());
    head.extend([0; 24]);

    head
}

fn thumbnail(pixels: &[u8]) -> Result<RandomAccessStreamReference> {
    let head = bitmap_head(pixels);
    let size = (head.len() + pixels.len()) as u64;

    // SAFETY: the stream copies the bytes that it is given.
    let stream: IRandomAccessStream = unsafe {
        let stream = SHCreateMemStream(Some(&head)).ok_or_else(Error::from_thread)?;
        stream.SetSize(size)?;
        stream.Seek(head.len() as i64, STREAM_SEEK_SET, None)?;
        stream
            .Write(pixels.as_ptr().cast(), pixels.len() as u32, None)
            .ok()?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT)?
    };

    RandomAccessStreamReference::CreateFromStream(&stream)
}

fn controls(window: HWND, message: u32) -> Result<SystemMediaTransportControls> {
    let interop = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
    // SAFETY: the window is live.
    let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(window)? };
    controls.SetIsPlayEnabled(true)?;
    controls.SetIsPauseEnabled(true)?;
    // It goes to the start of the file, or to the one before.
    controls.SetIsPreviousEnabled(true)?;
    let window = window.0 as isize;
    // It comes on a thread of Windows.
    controls.ButtonPressed(&TypedEventHandler::new(
        move |_, pressed: Ref<'_, SystemMediaTransportControlsButtonPressedEventArgs>| {
            let button = pressed.ok()?.Button()?;
            let window = HWND(window as *mut _);
            // SAFETY: posting to a window that is gone only fails.
            unsafe { PostMessageW(Some(window), message, WPARAM(button.0 as usize), LPARAM(0)) }
        },
    ))?;

    Ok(controls)
}

fn describe(controls: &SystemMediaTransportControls, about: &About) -> Result<()> {
    let updater = controls.DisplayUpdater()?;
    updater.ClearAll()?;
    let title = HSTRING::from(match about.tags.title.as_str() {
        "" => about.name.as_str(),
        title => title,
    });

    if about.video {
        updater.SetType(MediaPlaybackType::Video)?;
        let video = updater.VideoProperties()?;
        video.SetTitle(&title)?;
        video.SetSubtitle(&HSTRING::from(&about.tags.artist))?;
    } else {
        updater.SetType(MediaPlaybackType::Music)?;
        let music = updater.MusicProperties()?;
        music.SetTitle(&title)?;
        music.SetArtist(&HSTRING::from(&about.tags.artist))?;
        music.SetAlbumTitle(&HSTRING::from(&about.tags.album))?;
    }

    // The words are worth showing without it.
    if let Some(cover) = &about.cover
        && let Ok(cover) = thumbnail(cover)
    {
        updater.SetThumbnail(&cover)?;
    }

    updater.Update()
}

impl Overlay {
    /// Each press of a button sends `message` to the window, with the button as its first parameter.
    pub fn new(window: HWND, message: u32) -> Overlay {
        Overlay {
            controls: controls(window, message).ok(),
            told: None,
            whole: true,
        }
    }

    /// Shows what plays now, or takes Feather off the panel. What did not change is not told again.
    /// Playback does not need it, so a failure is only made good with the next change.
    pub fn show(&mut self, now: Option<Now>) {
        if self.told == now {
            return;
        }

        let before = std::mem::replace(&mut self.told, now).filter(|_| self.whole);
        self.whole = self.tell(before.as_ref()).is_ok();
    }

    /// `before` is what Windows knows for sure.
    fn tell(&self, before: Option<&Now>) -> Result<()> {
        let Some(controls) = &self.controls else {
            return Ok(());
        };
        let Some(now) = &self.told else {
            return controls.SetIsEnabled(false);
        };
        controls.SetIsNextEnabled(now.next)?;
        controls.SetPlaybackStatus(if now.playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        })?;

        if before.map(|before| &before.about) != Some(&now.about) {
            describe(controls, &now.about)?;
        }

        if before.is_none() {
            controls.SetIsEnabled(true)?;
        }

        Ok(())
    }
}

/// The button that a message of `Overlay::new` is about.
pub fn button(wparam: WPARAM) -> SystemMediaTransportControlsButton {
    SystemMediaTransportControlsButton(wparam.0 as i32)
}
