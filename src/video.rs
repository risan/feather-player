//! The graphics device, and drawing a picture with its video processor, which scales, converts the
//! colours and fills the bars around the picture.

use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice3;
use windows::core::{Interface, Result};

use crate::media::{Picture, Pixels};

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    /// Made for a video.
    pub video: bool,
}

impl Gpu {
    /// A video needs the graphics card. Its driver takes 10 MB, so without one Windows' own renderer,
    /// WARP, draws the controls. It also keeps a PC without a usable graphics driver working.
    pub fn new(video: bool) -> Result<Gpu> {
        // The driver's own threads would take 3 MB, and one thread draws all there is.
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT
            | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
        let card = (
            D3D_DRIVER_TYPE_HARDWARE,
            flags | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        );
        // It refuses to be made with support for video.
        let warp = (D3D_DRIVER_TYPE_WARP, flags);
        let mut device = None;
        let mut context = None;
        let mut result = Ok(());

        for (driver, flags) in if video { [card, warp] } else { [warp, card] } {
            // SAFETY: the two output pointers are writable for the call.
            result = unsafe {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };

            if result.is_ok() {
                break;
            }
        }

        result?;
        let (device, context): (ID3D11Device, ID3D11DeviceContext) =
            (device.unwrap(), context.unwrap());

        // The decoder and the renderer use the device from two threads.
        // SAFETY: the context is live. The return value is only the previous setting.
        unsafe {
            context
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true)
                .ok()
                .ok()
        };

        Ok(Gpu {
            device,
            context,
            video,
        })
    }

    /// Ends what still refers to released surfaces, and gives back what the driver set aside.
    pub fn trim(&self) {
        // SAFETY: the device and its context are live, and the context is cleared before the trim.
        unsafe {
            self.context.ClearState();
            self.context.Flush();

            if let Ok(device) = self.device.cast::<IDXGIDevice3>() {
                device.Trim();
            }
        }
    }
}

/// The largest rectangle of the shape `width` to `height` in the middle of the window.
pub fn fit(width: f64, height: f64, window: (u32, u32)) -> RECT {
    let (across, down) = (f64::from(window.0), f64::from(window.1));
    let scale = (across / width).min(down / height);
    let (width, height) = ((width * scale).round(), (height * scale).round());
    let left = ((across - width) / 2.0).floor() as i32;
    let top = ((down - height) / 2.0).floor() as i32;

    RECT {
        left,
        top,
        right: left + width as i32,
        bottom: top + height as i32,
    }
}

struct Setup {
    input: (u32, u32),
    output: (u32, u32),
    /// Made for pictures of two fields.
    fields: bool,
    /// The graphics card can turn a picture.
    rotates: bool,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

/// The texture that pictures from the processor's decoder are copied into.
struct Upload {
    size: (u32, u32),
    ten_bit: bool,
    texture: ID3D11Texture2D,
}

pub struct Blitter {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    setup: Option<Setup>,
    upload: Option<Upload>,
    target: Option<ID3D11VideoProcessorOutputView>,
}

impl Blitter {
    pub fn new(gpu: &Gpu) -> Result<Blitter> {
        Ok(Blitter {
            device: gpu.device.cast()?,
            context: gpu.context.cast()?,
            setup: None,
            upload: None,
            target: None,
        })
    }

    /// Releases the hold on the back buffer, which a resize needs.
    pub fn release_target(&mut self) {
        self.target = None;
    }

    fn set_up(&mut self, input: (u32, u32), output: (u32, u32), fields: bool) -> Result<()> {
        // Once made for fields it also takes whole pictures, which some files mix with them.
        let fields = fields
            || self
                .setup
                .as_ref()
                .is_some_and(|setup| setup.input == input && setup.fields);

        if self.setup.as_ref().is_some_and(|setup| {
            setup.input == input && setup.output == output && setup.fields == fields
        }) {
            return Ok(());
        }

        self.setup = None;
        self.target = None;
        let description = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: match fields {
                true => D3D11_VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST,
                false => D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            },
            InputWidth: input.0,
            InputHeight: input.1,
            OutputWidth: output.0,
            OutputHeight: output.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            ..Default::default()
        };

        // SAFETY: the description is complete, and the objects live as long as the setup.
        unsafe {
            let enumerator = self.device.CreateVideoProcessorEnumerator(&description)?;
            let processor = self.device.CreateVideoProcessor(&enumerator, 0)?;
            // The driver's picture "enhancements" change what the file holds.
            self.context
                .VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let mut caps = D3D11_VIDEO_PROCESSOR_CAPS::default();
            enumerator.GetVideoProcessorCaps(&mut caps)?;
            let rotates =
                caps.FeatureCaps & D3D11_VIDEO_PROCESSOR_FEATURE_CAPS_ROTATION.0 as u32 != 0;
            self.setup = Some(Setup {
                input,
                output,
                fields,
                rotates,
                enumerator,
                processor,
            });
        }

        Ok(())
    }

    /// Copies a picture from memory to the graphics card.
    fn upload(
        &mut self,
        context: &ID3D11DeviceContext,
        picture: &Picture,
        data: *const u8,
        pitch: u32,
    ) -> Result<ID3D11Texture2D> {
        let size = picture.storage();
        let ten_bit = picture.ten_bit();

        if !self
            .upload
            .as_ref()
            .is_some_and(|upload| upload.size == size && upload.ten_bit == ten_bit)
        {
            let description = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: if ten_bit {
                    DXGI_FORMAT_P010
                } else {
                    DXGI_FORMAT_NV12
                },
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_DECODER.0 as u32,
                ..Default::default()
            };
            let mut texture = None;
            // SAFETY: the description is complete and the output pointer is writable.
            unsafe {
                context
                    .GetDevice()?
                    .CreateTexture2D(&description, None, Some(&mut texture))?
            };
            self.upload = Some(Upload {
                size,
                ten_bit,
                texture: texture.unwrap(),
            });
        }

        let texture = self.upload.as_ref().unwrap().texture.clone();
        // SAFETY: the picture holds `size.1` rows of Y and half as many of UV, `pitch` bytes apart,
        // which is how Direct3D reads an NV12 or P010 source, and the texture has that size.
        unsafe { context.UpdateSubresource(&texture, 0, None, data.cast(), pitch, 0) };

        Ok(texture)
    }

    /// Draws `picture` into `area` of `back_buffer`, which is `window` large, with black around it
    /// where its shape differs. Returns where the picture went.
    pub fn draw(
        &mut self,
        context: &ID3D11DeviceContext,
        picture: &Picture,
        back_buffer: &ID3D11Texture2D,
        window: (u32, u32),
        area: RECT,
    ) -> Result<RECT> {
        let field = picture.top_field_first();
        self.set_up(picture.storage(), window, field.is_some())?;
        let (texture, slice) = match picture.pixels() {
            Pixels::Texture { texture, slice } => (texture.clone(), slice),
            Pixels::Memory { data, pitch } => (self.upload(context, picture, data, pitch)?, 0),
        };
        let setup = self.setup.as_ref().unwrap();
        let (left, top, width, height) = picture.visible();
        let source = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        let room = (
            (area.right - area.left).max(1) as u32,
            (area.bottom - area.top).max(1) as u32,
        );
        let rotation = match picture.rotation() {
            90 if setup.rotates => D3D11_VIDEO_PROCESSOR_ROTATION_90,
            180 if setup.rotates => D3D11_VIDEO_PROCESSOR_ROTATION_180,
            270 if setup.rotates => D3D11_VIDEO_PROCESSOR_ROTATION_270,
            _ => D3D11_VIDEO_PROCESSOR_ROTATION_IDENTITY,
        };
        let shape = (f64::from(width) * picture.pixel_aspect(), f64::from(height));
        // On its side, the picture's width is its height.
        let (across, down) = match rotation {
            D3D11_VIDEO_PROCESSOR_ROTATION_90 | D3D11_VIDEO_PROCESSOR_ROTATION_270 => {
                (shape.1, shape.0)
            }
            _ => shape,
        };
        let inside = fit(across, down, room);
        let destination = RECT {
            left: area.left + inside.left,
            top: area.top + inside.top,
            right: area.left + inside.right,
            bottom: area.top + inside.bottom,
        };

        // SAFETY: every structure is complete, the views belong to this enumerator, and the input
        // view is released after the blit that uses it.
        unsafe {
            if self.target.is_none() {
                let description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                self.device.CreateVideoProcessorOutputView(
                    back_buffer,
                    &setup.enumerator,
                    &description,
                    Some(&mut self.target),
                )?;
            }

            let description = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: slice,
                    },
                },
            };
            let mut view = None;
            self.device.CreateVideoProcessorInputView(
                &texture,
                &setup.enumerator,
                &description,
                Some(&mut view),
            )?;

            let processor = &setup.processor;
            self.context
                .VideoProcessorSetStreamColorSpace1(processor, 0, input_colours(picture));
            self.context.VideoProcessorSetOutputColorSpace1(
                processor,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            self.context
                .VideoProcessorSetStreamSourceRect(processor, 0, true, Some(&source));
            self.context
                .VideoProcessorSetStreamDestRect(processor, 0, true, Some(&destination));

            if setup.rotates {
                self.context
                    .VideoProcessorSetStreamRotation(processor, 0, true, rotation);
            }

            let format = match field {
                Some(true) => D3D11_VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST,
                Some(false) => D3D11_VIDEO_FRAME_FORMAT_INTERLACED_BOTTOM_FIELD_FIRST,
                None => D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            };
            self.context
                .VideoProcessorSetStreamFrameFormat(processor, 0, format);

            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: std::mem::ManuallyDrop::new(view),
                ..Default::default()
            };
            let result = self.context.VideoProcessorBlt(
                processor,
                self.target.as_ref().unwrap(),
                0,
                std::slice::from_ref(&stream),
            );
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);

            result.map(|()| destination)
        }
    }
}

/// How the numbers of a picture map to colours. An HDR picture is tone mapped by the driver.
fn input_colours(picture: &Picture) -> DXGI_COLOR_SPACE_TYPE {
    let top_left = picture.top_left_chroma();

    match (picture.transfer(), picture.matrix()) {
        (1, _) if top_left => DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_TOPLEFT_P2020,
        (1, _) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
        (2, _) if picture.full_range() => DXGI_COLOR_SPACE_YCBCR_FULL_GHLG_TOPLEFT_P2020,
        (2, _) => DXGI_COLOR_SPACE_YCBCR_STUDIO_GHLG_TOPLEFT_P2020,
        (_, 2020) if picture.full_range() => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P2020,
        (_, 2020) if top_left => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_TOPLEFT_P2020,
        (_, 2020) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P2020,
        (_, 601) if picture.full_range() => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
        (_, 601) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
        _ if picture.full_range() => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
        _ => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_shape_in_the_window() {
        let wide = fit(1920.0, 800.0, (1000, 1000));
        assert_eq!(
            (wide.left, wide.top, wide.right, wide.bottom),
            (0, 291, 1000, 708)
        );

        let tall = fit(4.0, 3.0, (1600, 900));
        assert_eq!(
            (tall.left, tall.top, tall.right, tall.bottom),
            (200, 0, 1400, 900)
        );
    }
}
