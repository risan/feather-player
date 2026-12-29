//! The subtitles over the picture.

use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Result, w};
use windows_numerics::Vector2;

use super::tools::*;
use super::{Painter, Report};
use crate::layout::{self, Layout, Rect};
use crate::subtitle::Text;

/// The subtitle as it was last laid out.
pub(super) struct Said {
    of: Vec<Arc<Text>>,
    text: Arc<str>,
    size: f32,
    width: f32,
    layout: IDWriteTextLayout,
    metrics: DWRITE_TEXT_METRICS,
}

impl Painter {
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
