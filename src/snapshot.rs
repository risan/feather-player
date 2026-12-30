//! Saves the picture of a film that shows as a PNG file: in its own size and shape, without the
//! subtitles and the controls. The render thread only starts the copy, and a thread of its own waits
//! for the graphics card and writes the file.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_FAIL, ERROR_ALREADY_EXISTS, GENERIC_WRITE, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::FileSystem::MoveFileW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{HSTRING, Result};

use crate::media::Picture;
use crate::player::Shared;
use crate::sys::{self, Com};
use crate::video::{Blitter, Gpu};

const SAVED: &str = "Saved in Pictures\\Feather Player";
const FAILED: &str = "The picture cannot be saved";
/// Of the name of the film in the name of the file.
const NAME_CHARS: usize = 120;
/// How often to look whether the graphics card is done with the copy, and for how long.
const LOOK: Duration = Duration::from_millis(2);
const LOOKS: u32 = 2000;
/// How long closing waits for the file.
const DROP_LIMIT: Duration = Duration::from_secs(2);
/// The largest side that a texture can have.
const LARGEST: f64 = 16384.0;

/// The folder that the pictures go to. `chosen` is the variable FEATHER_DATA, with which tests and
/// scripts keep everything in a folder of their own.
fn folder(chosen: Option<OsString>) -> Option<PathBuf> {
    if let Some(chosen) = chosen {
        return Some(PathBuf::from(chosen).join("Pictures")).filter(|folder| folder.is_absolute());
    }

    // SAFETY: the path that the shell returns ends in NUL and is freed with its allocator.
    let pictures = unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));

        text?
    };

    Some(Path::new(&pictures).join("Feather Player"))
}

/// Such as "Evening ferry 0-12-34". The name of a film can come from the web.
fn name(film: &str, seconds: f64) -> String {
    let film: String = film
        .chars()
        .map(|character| match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .take(NAME_CHARS)
        .collect();
    let film = match film.trim() {
        "" => "Picture",
        film => film,
    };
    let seconds = seconds.max(0.0) as u64;

    format!(
        "{film} {}-{:02}-{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// Gives a finished file its name in `folder`, with a number when another one has it already.
fn publish(finished: &Path, folder: &Path, name: &str) -> Result<()> {
    for number in 1..1000 {
        let path = folder.join(match number {
            1 => format!("{name}.png"),
            number => format!("{name} ({number}).png"),
        });

        // It never replaces a file, unlike `std::fs::rename`.
        // SAFETY: both paths end in NUL and live through the call.
        match unsafe {
            MoveFileW(
                &HSTRING::from(finished.as_os_str()),
                &HSTRING::from(path.as_os_str()),
            )
        } {
            Err(error) if error.code() == ERROR_ALREADY_EXISTS.to_hresult() => {}
            result => return result,
        }
    }

    Err(ERROR_ALREADY_EXISTS.into())
}

fn texture(device: &ID3D11Device, description: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut texture = None;
    // SAFETY: the description is complete and `texture` is writable.
    unsafe { device.CreateTexture2D(description, None, Some(&mut texture))? };

    Ok(texture.unwrap())
}

/// A copy of the picture on the graphics card.
struct Copy {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    /// Where the picture is in it.
    area: RECT,
}

// SAFETY: the device is free threaded, and multithread protection is on for its context.
unsafe impl Send for Copy {}

impl Copy {
    fn new(gpu: &Gpu, picture: &Picture) -> Result<Copy> {
        let (_, _, width, height) = picture.visible();
        let across = (f64::from(width) * picture.pixel_aspect()).clamp(1.0, LARGEST);
        let size = (across.round() as u32, height.max(1) as u32);
        let size = match picture.rotation() {
            90 | 270 => (size.1, size.0),
            _ => size,
        };
        let description = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let whole = RECT {
            left: 0,
            top: 0,
            right: size.0 as i32,
            bottom: size.1 as i32,
        };
        let texture = texture(&gpu.device, &description)?;
        let area = Blitter::new(gpu)?.draw(&gpu.context, picture, &texture, size, whole)?;

        Ok(Copy {
            device: gpu.device.clone(),
            context: gpu.context.clone(),
            texture,
            area,
        })
    }

    /// The same in memory that the processor can read, once the card has filled it.
    fn readable(&self) -> Result<ID3D11Texture2D> {
        let mut description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the texture is live and `description` is writable.
        unsafe { self.texture.GetDesc(&mut description) };
        description.Usage = D3D11_USAGE_STAGING;
        description.BindFlags = 0;
        description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let readable = texture(&self.device, &description)?;
        // SAFETY: both textures have the same size and format.
        unsafe {
            self.context.CopyResource(&readable, &self.texture);
            self.context.Flush();
        }

        Ok(readable)
    }

    fn write(&self, path: &Path) -> Result<()> {
        let texture = self.readable()?;
        let mut pixels = D3D11_MAPPED_SUBRESOURCE::default();
        let mut looks = 0;

        // A wait in `Map` would hold the context, which the render thread needs for the next picture.
        // SAFETY: the texture was made for reading, and `pixels` is writable.
        while let Err(error) = unsafe {
            self.context.Map(
                &texture,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut pixels),
            )
        } {
            looks += 1;

            if error.code() != DXGI_ERROR_WAS_STILL_DRAWING || looks > LOOKS {
                return Err(error);
            }

            std::thread::sleep(LOOK);
        }

        let row = |line: usize| {
            let start = line * pixels.RowPitch as usize + self.area.left as usize * 4;
            let length = (self.area.right - self.area.left) as usize * 4;

            // SAFETY: the texture stays mapped until all rows are written, and the area is within it.
            unsafe { std::slice::from_raw_parts(pixels.pData.cast::<u8>().add(start), length) }
        };
        let lines = self.area.top as usize..self.area.bottom as usize;
        let size = (
            (self.area.right - self.area.left) as u32,
            lines.len() as u32,
        );
        let result = write_png(path, size, lines.map(row));
        // SAFETY: mapped above, and no row is used any more.
        unsafe { self.context.Unmap(&texture, 0) };

        result
    }
}

/// Writes rows of BGRA pixels as a PNG file without transparency.
fn write_png<'a>(
    path: &Path,
    size: (u32, u32),
    rows: impl Iterator<Item = &'a [u8]>,
) -> Result<()> {
    let _com = Com::new();

    // SAFETY: COM is on this thread, and each row holds three bytes for each pixel.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or(E_FAIL)?;
        frame.Initialize(None)?;
        frame.SetSize(size.0, size.1)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;

        if format != GUID_WICPixelFormat24bppBGR {
            return Err(E_FAIL.into());
        }

        let mut line = Vec::with_capacity(size.0 as usize * 3);

        for row in rows {
            line.clear();
            line.extend(row.as_chunks::<4>().0.iter().flat_map(|pixel| &pixel[..3]));
            frame.WritePixels(1, line.len() as u32, &line)?;
        }

        frame.Commit()?;
        encoder.Commit()
    }
}

fn save(copy: Result<Copy>, folder: Option<PathBuf>, name: &str) -> Option<()> {
    let copy = copy.ok()?;
    let folder = folder?;
    std::fs::create_dir_all(&folder).ok()?;
    // Under a name of its own until it is complete.
    let unfinished = folder.join(format!("{}-{}.part", std::process::id(), sys::now()));
    File::create_new(&unfinished).ok()?;
    let saved = copy
        .write(&unfinished)
        .and_then(|()| publish(&unfinished, &folder, name));

    if saved.is_err() {
        std::fs::remove_file(&unfinished).ok();
    }

    saved.ok()
}

/// Saves one picture at a time. Dropping it waits for the one that is written, but not for long: the
/// folder can be on a network that hangs.
#[derive(Default)]
pub struct Saver(Option<JoinHandle<()>>);

impl Saver {
    /// Does nothing while the one before is still written. A notice of the file says how it went.
    pub fn save(&mut self, gpu: &Gpu, picture: &Picture, film: &str, shared: &Arc<Shared>) {
        if self.0.as_ref().is_some_and(|thread| !thread.is_finished()) {
            return;
        }

        let copy = Copy::new(gpu, picture);
        let name = name(film, picture.time());
        let shared = Arc::downgrade(shared);
        self.0 = Some(std::thread::spawn(move || {
            let saved = save(copy, folder(std::env::var_os("FEATHER_DATA")), &name);

            if let Some(shared) = shared.upgrade() {
                shared.tell(if saved.is_some() { SAVED } else { FAILED });
            }
        }));
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        let limit = Instant::now() + DROP_LIMIT;

        while self.0.as_ref().is_some_and(|thread| !thread.is_finished()) && Instant::now() < limit
        {
            std::thread::sleep(LOOK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_named_by_its_film_and_time() {
        assert_eq!(name("Evening ferry", 754.9), "Evening ferry 0-12-34");
        assert_eq!(
            name("What? A/B: \"x\"\n", 3600.0),
            "What_ A_B_ _x__ 1-00-00"
        );
        assert_eq!(name(" ", 0.0), "Picture 0-00-00");
        assert!(name(&"é".repeat(500), 0.0).chars().count() < 130);
    }

    #[test]
    fn the_folder_of_a_test_is_its_own() {
        let own = folder(Some(r"C:\made up".into()));
        assert_eq!(own, Some(r"C:\made up\Pictures".into()));
        assert_eq!(folder(Some("made up".into())), None);
    }

    #[test]
    fn a_png_is_written_beside_the_one_before() {
        let folder = std::env::temp_dir().join(format!("feather-snapshot-{}", std::process::id()));
        let rows = [[1, 2, 3, 0, 4, 5, 6, 0], [7, 8, 9, 0, 10, 11, 12, 0]];

        std::fs::create_dir_all(&folder).unwrap();
        let first = folder.join("Film 0-00-01.png");
        std::fs::write(&first, "of the user").unwrap();
        let unfinished = folder.join("1.part");

        for _ in 0..2 {
            write_png(&unfinished, (2, 2), rows.iter().map(|row| &row[..])).unwrap();
            publish(&unfinished, &folder, "Film 0-00-01").unwrap();
            assert!(!unfinished.exists());
        }

        assert_eq!(std::fs::read(&first).unwrap(), b"of the user");
        let data = std::fs::read(folder.join("Film 0-00-01 (2).png")).unwrap();
        assert!(data.starts_with(b"\x89PNG") && data.ends_with(b"IEND\xaeB`\x82"));
        assert!(folder.join("Film 0-00-01 (3).png").exists());
        assert!(publish(&unfinished, &folder, "Gone").is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
