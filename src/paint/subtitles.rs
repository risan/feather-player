//! The subtitles over the picture.

use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{Result, w};
use windows_numerics::Vector2;

use super::tools::*;
use super::{Film, Painter, Report};
use crate::layout::{self, Layout, Rect};
use crate::subtitle::{Image, ImagePart, Text};

/// The subtitle as it was last laid out.
pub(super) struct Said {
    of: Vec<Arc<Text>>,
    text: Arc<str>,
    size: f32,
    width: f32,
    layout: IDWriteTextLayout,
    metrics: DWRITE_TEXT_METRICS,
}

/// The picture subtitle that shows, on the graphics card.
pub(super) struct Seen {
    of: Arc<Text>,
    parts: Vec<ID2D1Bitmap1>,
}

/// Subtitles of a DVD and of television of that time, whose pixels are no squares.
const NARROW: u32 = 720;

/// Where the screen of a picture subtitle lies over the film: its left, its top, and the size of one of
/// its pixels. Films are often cut at the top and the bottom, and their subtitles are not.
fn screen_over(film: Film, screen: (u32, u32)) -> (f32, f32, f32, f32) {
    let area = film.area;
    let (width, height) = (screen.0 as f32, screen.1 as f32);
    let (across, down) = if screen.0 as i32 == film.pixels.0 {
        (
            area.width() / width,
            area.height() / film.pixels.1.max(1) as f32,
        )
    } else if screen.0 <= NARROW {
        (area.width() / width, area.height() / height)
    } else {
        let scale = (area.width() / width).max(area.height() / height);

        (scale, scale)
    };

    (
        (area.left + area.right - width * across) / 2.0,
        (area.top + area.bottom - height * down) / 2.0,
        across,
        down,
    )
}

/// Where each part of a picture subtitle goes. Those in the lower half stay above `bottom`, which moves
/// them up together, and those in the upper half below `top`.
fn places(image: &Image, film: Film, top: f32, bottom: f32) -> Vec<Rect> {
    let (left, above, across, down) = screen_over(film, image.screen);
    let mut places: Vec<Rect> = image
        .parts
        .iter()
        .map(|part| {
            Rect::new(
                left + part.left as f32 * across,
                above + part.top as f32 * down,
                part.width as f32 * across,
                part.height as f32 * down,
            )
        })
        .collect();
    let middle = (film.area.top + film.area.bottom) / 2.0;
    let low = |place: &Rect| place.top >= middle;
    let lowest = places
        .iter()
        .filter(|place| low(place))
        .fold(bottom, |lowest, place| lowest.max(place.bottom));
    let highest = places
        .iter()
        .filter(|place| !low(place))
        .fold(top, |highest, place| highest.min(place.top));

    for place in &mut places {
        let by = match low(place) {
            true => bottom - lowest,
            false => top - highest,
        };
        place.top += by;
        place.bottom += by;
    }

    places
}

impl Painter {
    /// The pictures of a subtitle on the graphics card, kept while it shows. The film goes on without
    /// one that the card does not take.
    fn upload(&mut self, said: &Arc<Text>, image: &Image) -> &Seen {
        if !self
            .seen
            .as_ref()
            .is_some_and(|seen| Arc::ptr_eq(&seen.of, said))
        {
            self.seen = None;
            let properties = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let bitmap = |part: &ImagePart| {
                let pixels: Vec<[u8; 4]> = part
                    .pixels
                    .iter()
                    .map(|number| part.colours[usize::from(*number)])
                    .collect();
                let size = D2D_SIZE_U {
                    width: part.width,
                    height: part.height,
                };
                // SAFETY: `pixels` holds `height` rows of `width` pixels of 4 bytes, which are copied.
                unsafe {
                    self.context.CreateBitmap(
                        size,
                        Some(pixels.as_ptr().cast()),
                        part.width * 4,
                        &properties,
                    )
                }
            };
            let parts = image.parts.iter().map(bitmap).collect::<Result<_>>();

            self.seen = Some(Seen {
                of: said.clone(),
                parts: parts.unwrap_or_default(),
            });
        }

        self.seen.as_ref().unwrap()
    }

    /// A picture subtitle, where its file wants it, but above the controls while these show, as
    /// `subtitles` does it.
    pub(super) fn picture_subtitle(
        &mut self,
        said: &Arc<Text>,
        film: Film,
        layout: &Layout,
        controls: f32,
        lowest: Option<f32>,
        report: &mut Report,
    ) {
        let Some(image) = &said.image else {
            return;
        };
        let plain = layout.stage.bottom - 4.0;
        let bottom = plain - (layout::BAR_HEIGHT + 16.0) * controls;
        let bottom = lowest.map_or(bottom, |lowest| bottom.min(lowest));
        let top = layout.stage.top.max(layout.title.bottom * controls);
        let places = places(image, film, top, bottom);
        let context = self.context.clone();
        let seen = self.upload(said, image);

        for ((bitmap, part), place) in seen.parts.iter().zip(&image.parts).zip(&places) {
            // Fine lines get holes when every second pixel or more is left out.
            let mode = match place.width() * 2.0 < part.width as f32 {
                true => D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                false => D2D1_INTERPOLATION_MODE_LINEAR,
            };
            // SAFETY: between BeginDraw and EndDraw, and the bitmap is live.
            unsafe { context.DrawBitmap(bitmap, Some(&area(*place)), 1.0, mode, None, None) };
        }

        report.subtitle = "(picture)".into();
        report.subtitle_box = places
            .into_iter()
            .reduce(|all, place| Rect {
                left: all.left.min(place.left),
                top: all.top.min(place.top),
                right: all.right.max(place.right),
                bottom: all.bottom.max(place.bottom),
            })
            .unwrap_or_default();
    }

    /// The layout of the subtitles, kept while they stay the same.
    fn lay_out(&mut self, said: &[Arc<Text>], size: f32, width: f32) -> Result<&Said> {
        let same = self
            .said
            .as_ref()
            .is_some_and(|last| last.of == said && last.size == size && last.width == width);

        if !same {
            self.said = Some(self.lay_out_anew(said, size, width)?);
        }

        Ok(self.said.as_ref().unwrap())
    }

    fn lay_out_anew(&self, said: &[Arc<Text>], size: f32, width: f32) -> Result<Said> {
        let mut text = String::new();
        let mut italic = Vec::new();

        for one in said {
            if !text.is_empty() {
                text.push('\n');
            }

            let before = text.encode_utf16().count() as u32;
            italic.extend(
                one.italic
                    .iter()
                    .map(|range| (before + range.start, range.end - range.start)),
            );
            text += &one.text;
        }

        let mut metrics = DWRITE_TEXT_METRICS::default();

        // SAFETY: the layout copies the text, and `metrics` is writable.
        let layout = unsafe {
            let format = self.fonts.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let layout =
                self.fonts
                    .CreateTextLayout(&self.units(&text), &format, width, 10_000.0)?;

            for (start, length) in &italic {
                let range = DWRITE_TEXT_RANGE {
                    startPosition: *start,
                    length: *length,
                };
                layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
            }

            layout.GetMetrics(&mut metrics)?;

            layout
        };

        Ok(Said {
            of: said.to_vec(),
            text: text.into(),
            size,
            width,
            layout,
            metrics,
        })
    }

    /// The subtitles, centred near the bottom of the picture, and above the controls while these
    /// show. `lowest` is where something else starts below them.
    pub(super) fn subtitles(
        &mut self,
        said: &[Arc<Text>],
        picture: Rect,
        layout: &Layout,
        controls: f32,
        lowest: Option<f32>,
        report: &mut Report,
    ) -> Result<()> {
        let size = (picture.height() * 0.045).max(16.0);
        let width = picture.width() * 0.8;
        let outline = (size * 0.07).clamp(1.0, 4.0);
        let plain = picture.bottom - (picture.height() * 0.04).max(8.0);
        let lifted = plain.min(layout.stage.bottom - layout::BAR_HEIGHT - 20.0);
        let bottom = plain + (lifted - plain) * controls;
        let bottom = lowest.map_or(bottom, |lowest| bottom.min(lowest));
        let brush = self.brush.clone();
        let context = self.context.clone();
        let left = (picture.left + picture.right - width) / 2.0;
        let said = self.lay_out(said, size, width)?;
        let height = said.metrics.height;
        let top = (bottom - height).max(layout.stage.top);
        report.subtitle = said.text.clone();
        report.subtitle_box = Rect::new(
            left + said.metrics.left,
            top,
            said.metrics.widthIncludingTrailingWhitespace,
            height,
        );
        let draw = |across: f32, down: f32, colour: D2D1_COLOR_F| {
            let origin = Vector2 {
                x: left + across,
                y: top + down,
            };

            // SAFETY: between BeginDraw and EndDraw, and the brush and the layout are live.
            unsafe {
                brush.SetColor(&colour);
                context.DrawTextLayout(origin, &said.layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        };

        // SAFETY: sets how this context draws text, and is set back below.
        unsafe { context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        // A soft shadow below, then a dark outline all round, then the letters.
        draw(0.0, outline * 2.0, colour(0x00000066));

        for step in 0..16 {
            let angle = step as f32 * std::f32::consts::TAU / 16.0;
            draw(
                outline * angle.cos(),
                outline * angle.sin(),
                colour(0x000000e0),
            );
        }

        draw(0.0, 0.0, WHITE);
        // SAFETY: see above.
        unsafe { context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_DEFAULT) };

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(area: Rect, pixels: (i32, i32)) -> Film {
        Film { area, pixels }
    }

    #[test]
    fn the_screen_of_a_picture_subtitle_fits_the_film() {
        let film_of =
            |width: f32, height: f32, pixels| film(Rect::new(0.0, 0.0, width, height), pixels);

        // A film of 1920 x 800 in half its size: the screen reaches 140 lines over it on both sides.
        let cut = screen_over(film_of(960.0, 400.0, (1920, 800)), (1920, 1080));
        assert_eq!(cut, (0.0, -70.0, 0.5, 0.5));
        // The same in 4K, and one that is cut at its sides.
        let large = screen_over(film_of(1920.0, 800.0, (3840, 1600)), (1920, 1080));
        assert_eq!(large, (0.0, -140.0, 1.0, 1.0));
        let old = screen_over(film_of(1440.0, 1080.0, (1440, 1080)), (1920, 1080));
        assert_eq!(old, (-240.0, 0.0, 1.0, 1.0));
        // A wide film of a DVD, and one that was made larger.
        let dvd = screen_over(film_of(1024.0, 576.0, (720, 576)), (720, 576));
        assert_eq!(dvd, (0.0, 0.0, 1024.0 / 720.0, 1.0));
        let larger = screen_over(film_of(1440.0, 1080.0, (1440, 1080)), (720, 480));
        assert_eq!(larger, (0.0, 0.0, 2.0, 2.25));
    }

    #[test]
    fn picture_subtitles_make_way_for_the_controls() {
        let part = |top: i32| ImagePart {
            left: 100,
            top,
            width: 200,
            height: 50,
            pixels: Vec::new(),
            colours: Vec::new(),
        };
        let image = Image {
            screen: (1920, 1080),
            parts: vec![part(20), part(900), part(1000)],
        };
        let film = film(Rect::new(0.0, 0.0, 1920.0, 1080.0), (1920, 1080));
        let tops = |top: f32, bottom: f32| -> Vec<f32> {
            places(&image, film, top, bottom)
                .iter()
                .map(|place| place.top)
                .collect()
        };

        assert_eq!(tops(0.0, 1080.0), [20.0, 900.0, 1000.0]);
        // The two at the bottom keep their distance.
        assert_eq!(tops(32.0, 1000.0), [32.0, 850.0, 950.0]);
    }
}
