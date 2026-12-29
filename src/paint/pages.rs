//! What fills the window in place of a picture: the empty window and music, and the list of files.

use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Result;
use windows_numerics::Matrix3x2;

use super::tools::*;
use super::{Painter, Playback, Report, View};
use crate::layout::{self, Layout, Part, Rect};
use crate::playlist;

impl Painter {
    pub(super) fn empty(&self, view: &View, layout: &Layout, report: &mut Report) -> Result<()> {
        self.recent(view, layout, report)?;
        let Some(button) = layout.part(Part::Open) else {
            return Ok(());
        };
        let back = if view.hover == Some(Part::Open) {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        self.round(button, 5.0, back);
        self.text(
            layout::words(Part::Open, false).0,
            &self.formats.button,
            button,
            ACCENT_INK,
            Align::Middle,
        );

        if view.focus == Some(Part::Open) {
            self.ring(button);
        }

        let middle = (button.top + button.bottom) / 2.0;
        let width = self.width("Ctrl O", &self.formats.key)? + 14.0;
        let key = Rect::new(button.right + layout::OPEN_GAP, middle - 9.0, width, 18.0);
        self.outline(key, 4.0, colour(0xffffff30), 1.0);
        self.text("Ctrl O", &self.formats.key, key, DIM, Align::Middle);
        let after = key.right + layout::OPEN_GAP;
        let hint = Rect::new(after, button.top, 200.0, button.height());
        self.text(
            "or drop it here",
            &self.formats.body,
            hint,
            DIM,
            Align::Left,
        );

        Ok(())
    }

    /// The recent files, each with where it was left or how long it is.
    fn recent(&self, view: &View, layout: &Layout, report: &mut Report) -> Result<()> {
        for (part, row) in &layout.parts {
            let Part::Recent(index) = *part else {
                continue;
            };
            let Some((name, time)) = view.recent.get(index) else {
                continue;
            };

            if view.hover == Some(*part) {
                self.round(*row, 5.0, colour_of_hover(0x10));
            }

            if view.focus == Some(*part) {
                self.outline(*row, 5.0, ACCENT, 2.0);
            }

            let width = self.width(time, &self.formats.small)?;
            let right = Rect {
                left: row.right - 10.0 - width,
                right: row.right - 10.0,
                ..*row
            };
            self.text(time, &self.formats.small, right, DIM, Align::Left);
            let left = Rect {
                left: row.left + 10.0,
                right: right.left - 10.0,
                ..*row
            };
            self.text(name, &self.formats.body, left, TEXT, Align::Left);
            report.recent += &format!("{name}|{time}\n");
        }

        Ok(())
    }

    pub(super) fn music(
        &mut self,
        view: &View,
        playback: &Playback,
        layout: &Layout,
    ) -> Result<()> {
        let stage = layout.stage;
        let room = stage.bottom - layout::BAR_HEIGHT - stage.top;
        let top = stage.top + ((room - layout::COVER) / 2.0).max(8.0);
        let cover = Rect::new(16.0, top, layout::COVER, layout::COVER);

        match &playback.cover {
            Some(pixels) => {
                let brush = self.cover_brush(pixels)?;
                // SAFETY: see `fill`.
                unsafe {
                    brush.SetTransform(&Matrix3x2::translation(cover.left, cover.top));
                    let shape = D2D1_ROUNDED_RECT {
                        rect: area(cover),
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    self.context.FillRoundedRectangle(&shape, &brush);
                }
            }
            None => {
                self.round(cover, 6.0, LINE);
                self.text("\u{e8d6}", &self.formats.note, cover, DIM, Align::Middle);
            }
        }

        let tags = &playback.tags;
        let title = match tags.title.as_str() {
            "" => view.name.as_str(),
            title => title,
        };
        let by: Vec<&str> = [&tags.artist, &tags.album]
            .into_iter()
            .filter(|part| !part.is_empty())
            .map(String::as_str)
            .collect();
        let by = by.join(" \u{b7} ");
        // The message of a damaged file takes the place of the format.
        let (last, colour) = match playback.message.as_str() {
            "" => (tags.format.as_str(), DIM),
            message => (message, ACCENT),
        };
        // Each line with the space above it and its height.
        let lines = [
            (title, &self.formats.title, TEXT, 0.0, 28.0),
            (by.as_str(), &self.formats.body, DIM, 2.0, 18.0),
            (last, &self.formats.small, colour, 12.0, 16.0),
        ];
        let height: f32 = lines
            .iter()
            .filter(|line| !line.0.is_empty())
            .map(|line| line.3 + line.4)
            .sum();
        let mut down = top + (layout::COVER - height) / 2.0;

        for (text, format, colour, space, line) in lines {
            if text.is_empty() {
                continue;
            }

            let rect = Rect {
                left: cover.right + 16.0,
                top: down + space,
                right: stage.right - 16.0,
                bottom: down + space + line,
            };
            down = rect.bottom;
            self.text(text, format, rect, colour, Align::Left);
        }

        Ok(())
    }

    /// The bitmap of the cover, made once for each cover.
    fn cover_brush(&mut self, pixels: &Arc<Vec<u8>>) -> Result<ID2D1BitmapBrush1> {
        if let Some((held, brush)) = &self.cover
            && Arc::ptr_eq(held, pixels)
        {
            return Ok(brush.clone());
        }

        let side = (pixels.len() / 4).isqrt() as u32;
        // This makes the bitmap `COVER` wide, whatever the screen's scaling is now.
        let dpi = side as f32 * 96.0 / layout::COVER;
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let size = D2D_SIZE_U {
            width: side,
            height: side,
        };

        // SAFETY: `pixels` holds `side` rows of `side` BGRA pixels, which the bitmap copies.
        let brush = unsafe {
            let bitmap = self.context.CreateBitmap(
                size,
                Some(pixels.as_ptr().cast()),
                side * 4,
                &properties,
            )?;
            self.context.CreateBitmapBrush(&bitmap, None, None)?
        };
        self.cover = Some((pixels.clone(), brush.clone()));

        Ok(brush)
    }

    pub(super) fn list(&self, view: &View, list: Rect) {
        self.fill(list, PANEL);

        if list.left > 0.0 {
            self.fill(Rect::new(list.left, list.top, 1.0, list.height()), LINE);
        } else {
            self.fill(Rect::new(list.left, list.top, list.width(), 1.0), LINE);
        }

        let paths = &view.files.paths;
        let count = match paths.len() {
            1 => "1 file".into(),
            count => format!("{count} files"),
        };
        let header = match view.files.folder.as_str() {
            "" => count,
            folder => format!("{folder} \u{b7} {count}"),
        };
        let text = Rect::new(list.left + 12.0, list.top + 6.0, list.width() - 24.0, 22.0);
        self.text(&header, &self.formats.heading, text, DIM, Align::Left);
        let rows = layout::rows(list);
        let first = (view.scroll / layout::LIST_ROW) as usize;
        let shown = (rows.height() / layout::LIST_ROW) as usize + 2;

        // SAFETY: popped below, within the same drawing.
        unsafe {
            self.context
                .PushAxisAlignedClip(&area(rows), D2D1_ANTIALIAS_MODE_ALIASED);
        }

        for (index, path) in paths.iter().enumerate().skip(first).take(shown) {
            let row = layout::row(list, index, view.scroll);
            let current = index == view.current;

            if current {
                self.fill(row, colour(0xe9a44c17));
                self.fill(Rect::new(row.left, row.top, 2.0, row.height()), ACCENT);
            } else if view.list_hover == Some(index) && view.hover == Some(Part::List) {
                self.fill(row, colour_of_hover(0x14));
            }

            if view.focus == Some(Part::List) && view.list_focus == Some(index) {
                self.outline(row, 3.0, ACCENT, 2.0);
            }

            let text = Rect {
                left: row.left + 12.0,
                right: row.right - 12.0,
                ..row
            };
            let colour = if current { ACCENT } else { TEXT };
            let name = playlist::name(path);
            self.text(&name, &self.formats.small, text, colour, Align::Left);
        }

        // SAFETY: pushed above.
        unsafe { self.context.PopAxisAlignedClip() };
    }
}
