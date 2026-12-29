//! What everything is drawn with: the colours, the fonts and the shapes.

use std::cell::Ref;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Interface, PCWSTR, Result, w};
use windows_numerics::Vector2;

use super::Painter;
use crate::layout::Rect;

pub(super) const fn colour(rgba: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (rgba >> 24) as f32 / 255.0,
        g: (rgba >> 16 & 0xff) as f32 / 255.0,
        b: (rgba >> 8 & 0xff) as f32 / 255.0,
        a: (rgba & 0xff) as f32 / 255.0,
    }
}

pub(super) const BACKGROUND: D2D1_COLOR_F = colour(0x121110ff);
pub(super) const PANEL: D2D1_COLOR_F = colour(0x1a1917ff);
pub(super) const POPUP: D2D1_COLOR_F = colour(0x1f1d1bf5);
pub(super) const TEXT: D2D1_COLOR_F = colour(0xf0ede8ff);
pub(super) const TITLE: D2D1_COLOR_F = colour(0xd8d4ccff);
pub(super) const WHITE: D2D1_COLOR_F = colour(0xffffffff);
pub(super) const DIM: D2D1_COLOR_F = colour(0xa19b92ff);
pub(super) const ACCENT: D2D1_COLOR_F = colour(0xe9a44cff);
pub(super) const ACCENT_HOVER: D2D1_COLOR_F = colour(0xf2b766ff);
/// Text on the accent colour.
pub(super) const ACCENT_INK: D2D1_COLOR_F = colour(0x1b1206ff);
pub(super) const LINE: D2D1_COLOR_F = colour(0xffffff14);

pub(super) fn area(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

#[derive(Clone, Copy)]
pub(super) enum Align {
    Left,
    Middle,
}

pub(super) fn colour_of_hover(alpha: u32) -> D2D1_COLOR_F {
    colour(0xffffff00 | alpha)
}

pub(super) fn colour_of_close(alpha: u32) -> D2D1_COLOR_F {
    colour(0xc42b1c00 | alpha)
}

pub(super) struct Formats {
    pub(super) body: IDWriteTextFormat,
    pub(super) small: IDWriteTextFormat,
    pub(super) heading: IDWriteTextFormat,
    pub(super) button: IDWriteTextFormat,
    pub(super) key: IDWriteTextFormat,
    pub(super) title: IDWriteTextFormat,
    pub(super) icon: IDWriteTextFormat,
    pub(super) large_icon: IDWriteTextFormat,
    pub(super) small_icon: IDWriteTextFormat,
    pub(super) note: IDWriteTextFormat,
    pub(super) section: IDWriteTextFormat,
}

impl Formats {
    pub(super) fn new(fonts: &IDWriteFactory) -> Result<(Formats, Glyphs)> {
        let text = match has_family(fonts, w!("Segoe UI Variable Text")) {
            true => w!("Segoe UI Variable Text"),
            false => w!("Segoe UI"),
        };
        let (icons, glyphs) = match has_family(fonts, w!("Segoe Fluent Icons")) {
            true => (w!("Segoe Fluent Icons"), FLUENT),
            false => (w!("Segoe MDL2 Assets"), MDL2),
        };
        let regular = DWRITE_FONT_WEIGHT_NORMAL;
        let bold = DWRITE_FONT_WEIGHT_SEMI_BOLD;
        let formats = Formats {
            body: format(fonts, text, 13.0, regular)?,
            small: format(fonts, text, 12.0, regular)?,
            heading: format(fonts, text, 12.0, bold)?,
            button: format(fonts, text, 13.0, bold)?,
            key: format(fonts, text, 11.0, regular)?,
            title: format(fonts, text, 21.0, bold)?,
            icon: format(fonts, icons, 16.0, regular)?,
            large_icon: format(fonts, icons, 19.0, regular)?,
            small_icon: format(fonts, icons, 10.0, regular)?,
            note: format(fonts, icons, 40.0, regular)?,
            section: format(fonts, text, 11.0, bold)?,
        };

        Ok((formats, glyphs))
    }
}

/// The glyphs of the icon font. Windows 10 has the older font, without some of the filled ones.
pub(super) struct Glyphs {
    pub(super) play: &'static str,
    pub(super) pause: &'static str,
    pub(super) previous: &'static str,
    pub(super) next: &'static str,
}

const FLUENT: Glyphs = Glyphs {
    play: "\u{f5b0}",
    pause: "\u{f8ae}",
    previous: "\u{f8ac}",
    next: "\u{f8ad}",
};
const MDL2: Glyphs = Glyphs {
    play: "\u{f5b0}",
    pause: "\u{e769}",
    previous: "\u{e892}",
    next: "\u{e893}",
};

fn has_family(fonts: &IDWriteFactory, name: PCWSTR) -> bool {
    let mut collection = None;
    let mut index = 0;
    let mut exists = Default::default();

    // SAFETY: the pointers are writable and the name is a static string.
    unsafe {
        fonts
            .GetSystemFontCollection(&mut collection, false)
            .and_then(|()| match &collection {
                Some(collection) => collection.FindFamilyName(name, &mut index, &mut exists),
                None => Ok(()),
            })
            .is_ok()
            && exists.as_bool()
    }
}

fn format(
    fonts: &IDWriteFactory,
    family: PCWSTR,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    // SAFETY: plain creation calls with valid arguments.
    unsafe {
        let format = fonts.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            ..Default::default()
        };
        format.SetTrimming(&trimming, &fonts.CreateEllipsisTrimmingSign(&format)?)?;

        Ok(format)
    }
}

/// A darkening from the top or the bottom of the picture, behind the controls.
pub(super) fn shade(
    context: &ID2D1DeviceContext,
    stops: &[(f32, u32)],
) -> Result<ID2D1LinearGradientBrush> {
    let stops: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|(position, rgba)| D2D1_GRADIENT_STOP {
            position: *position,
            color: colour(*rgba),
        })
        .collect();

    // SAFETY: the stops are a complete list, and the collection lives as long as the brush.
    unsafe {
        let stops = context.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT,
        )?;
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default();

        context.CreateLinearGradientBrush(
            &line,
            None,
            &stops.cast::<ID2D1GradientStopCollection>()?,
        )
    }
}

impl Painter {
    pub(super) fn fill(&self, rect: Rect, colour: D2D1_COLOR_F) {
        // SAFETY: between BeginDraw and EndDraw, as for every call of this kind below.
        unsafe {
            self.brush.SetColor(&colour);
            self.context.FillRectangle(&area(rect), &self.brush);
        }
    }

    pub(super) fn round(&self, rect: Rect, radius: f32, colour: D2D1_COLOR_F) {
        let shape = D2D1_ROUNDED_RECT {
            rect: area(rect),
            radiusX: radius,
            radiusY: radius,
        };

        // SAFETY: see `fill`.
        unsafe {
            self.brush.SetColor(&colour);
            self.context.FillRoundedRectangle(&shape, &self.brush);
        }
    }

    pub(super) fn outline(&self, rect: Rect, radius: f32, colour: D2D1_COLOR_F, width: f32) {
        let half = width / 2.0;
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left + half,
                top: rect.top + half,
                right: rect.right - half,
                bottom: rect.bottom - half,
            },
            radiusX: radius,
            radiusY: radius,
        };

        // SAFETY: see `fill`.
        unsafe {
            self.brush.SetColor(&colour);
            self.context
                .DrawRoundedRectangle(&shape, &self.brush, width, None);
        }
    }

    pub(super) fn dot(&self, x: f32, y: f32, radius: f32, colour: D2D1_COLOR_F) {
        let shape = D2D1_ELLIPSE {
            point: Vector2 { x, y },
            radiusX: radius,
            radiusY: radius,
        };

        // SAFETY: see `fill`.
        unsafe {
            self.brush.SetColor(&colour);
            self.context.FillEllipse(&shape, &self.brush);
        }
    }

    pub(super) fn gradient(&self, brush: &ID2D1LinearGradientBrush, rect: Rect, opacity: f32) {
        // SAFETY: see `fill`.
        unsafe {
            brush.SetStartPoint(Vector2 {
                x: 0.0,
                y: rect.top,
            });
            brush.SetEndPoint(Vector2 {
                x: 0.0,
                y: rect.bottom,
            });
            brush.SetOpacity(opacity);
            self.context.FillRectangle(&area(rect), brush);
        }
    }

    pub(super) fn text(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: Rect,
        colour: D2D1_COLOR_F,
        align: Align,
    ) {
        let alignment = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Middle => DWRITE_TEXT_ALIGNMENT_CENTER,
        };

        // SAFETY: see `fill`.
        unsafe {
            // Only fails for a value that is not an alignment.
            format.SetTextAlignment(alignment).ok();
            self.brush.SetColor(&colour);
            self.context.DrawText(
                &self.units(text),
                format,
                &area(rect),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub(super) fn width(&self, text: &str, format: &IDWriteTextFormat) -> Result<f32> {
        let mut metrics = DWRITE_TEXT_METRICS::default();

        // SAFETY: the layout copies the text, and `metrics` is writable.
        unsafe {
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            self.fonts
                .CreateTextLayout(&self.units(text), format, 10_000.0, 100.0)?
                .GetMetrics(&mut metrics)?;
        }

        Ok(metrics.widthIncludingTrailingWhitespace.ceil())
    }

    /// The text as DirectWrite takes it, in memory that every text uses again.
    pub(super) fn units(&self, text: &str) -> Ref<'_, [u16]> {
        let mut units = self.units.borrow_mut();
        units.clear();
        units.extend(text.encode_utf16());
        drop(units);

        Ref::map(self.units.borrow(), Vec::as_slice)
    }

    /// Words on a dark ground, over whatever is there. They are cut where `rect` ends.
    pub(super) fn pill(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: Rect,
        colour_of_text: D2D1_COLOR_F,
    ) {
        self.round(rect, 4.0, colour(0x000000cc));
        self.text(text, format, rect, colour_of_text, Align::Middle);
    }

    /// The check mark at the right end of a row of a menu.
    pub(super) fn check_mark(&self, row: Rect) {
        let place = Rect {
            left: row.right - 24.0,
            ..row
        };
        let format = &self.formats.small_icon;
        self.text("\u{e73e}", format, place, ACCENT, Align::Middle);
    }

    pub(super) fn popup(&self, rect: Rect, radius: f32) {
        self.round(rect, radius, POPUP);
        self.outline(rect, radius, colour(0xffffff1c), 1.0);
    }
}
