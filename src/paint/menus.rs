//! What opens over everything else: the menus of the buttons, and the tooltips.

use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::Result;
use windows_numerics::Vector2;

use super::tools::*;
use super::{Painter, Report, Scene, View};
use crate::layout::{self, Layout, Part, Rect, Row, SPEEDS};
use crate::playlist;

impl Painter {
    pub(super) fn speeds(&self, view: &View, layout: &Layout, highlighted: usize) {
        let Some(menu) = layout.speed_menu() else {
            return;
        };
        self.popup(menu, 7.0);

        for (index, speed) in SPEEDS.into_iter().enumerate() {
            let item = layout::menu_item(menu, index);

            if index == highlighted {
                self.round(item, 4.0, colour_of_hover(0x14));
            }

            let text = Rect {
                left: item.left + 9.0,
                ..item
            };
            let label = layout::speed_text(speed);
            self.text(&label, &self.formats.body, text, TEXT, Align::Left);

            if speed == view.speed {
                self.check_mark(item);
            }
        }
    }

    pub(super) fn tracks(
        &self,
        view: &View,
        layout: &Layout,
        highlighted: usize,
        report: &mut Report,
    ) -> Result<()> {
        let rows = &view.rows;
        let Some(menu) = layout.tracks_menu(rows) else {
            return Ok(());
        };
        let shown = layout::tracks_view(menu);
        self.popup(menu, 7.0);

        // SAFETY: popped below, within the same drawing.
        unsafe {
            self.context
                .PushAxisAlignedClip(&area(shown), D2D1_ANTIALIAS_MODE_ALIASED);
        }

        for (index, row) in rows.iter().enumerate() {
            let place = layout::tracks_row(menu, rows, index, view.menu_scroll);

            if place.bottom <= shown.top || place.top >= shown.bottom {
                continue;
            }

            let inner = Rect {
                left: place.left + 9.0,
                right: place.right - 9.0,
                ..place
            };

            match row {
                Row::Separator => {
                    let line =
                        Rect::new(place.left + 4.0, place.top + 5.0, place.width() - 8.0, 1.0);
                    self.fill(line, colour(0xffffff1c));
                }
                Row::Heading(name) => {
                    self.text(name, &self.formats.section, inner, DIM, Align::Left);
                    report.menu += &format!("{name}\n");
                }
                Row::Item {
                    text, on, enabled, ..
                } => {
                    if index == highlighted && *enabled {
                        self.round(place, 4.0, colour_of_hover(0x14));
                    }

                    let mut name = Rect {
                        right: place.right - 24.0,
                        ..inner
                    };
                    let mut mark = "";

                    if !*enabled {
                        let note = "not supported";
                        let width = self.width(note, &self.formats.small)?;
                        let right = Rect {
                            left: inner.right - width,
                            ..inner
                        };
                        self.text(note, &self.formats.small, right, DIM, Align::Left);
                        name.right = right.left - 8.0;
                        mark = " (not supported)";
                    }

                    let ink = if *enabled { TEXT } else { colour(0xffffff59) };
                    self.text(text, &self.formats.body, name, ink, Align::Left);

                    if *on {
                        self.check_mark(place);
                        mark = " *";
                    }

                    report.menu += &format!("{text}{mark}\n");
                }
            }
        }

        // SAFETY: pushed above.
        unsafe { self.context.PopAxisAlignedClip() };

        Ok(())
    }

    /// Draws the tooltip that is wanted, and returns the part that it is of.
    pub(super) fn tooltip(&self, scene: &Scene) -> Result<Option<Part>> {
        let Scene {
            view,
            playback,
            layout,
            ..
        } = *scene;
        let Some(part) = view.tooltip else {
            return Ok(None);
        };

        // A row of the list: its whole name, when it did not fit.
        if part == Part::List {
            let (Some(list), Some(index)) = (layout.list, view.list_hover) else {
                return Ok(None);
            };
            let Some(name) = view.files.paths.get(index).map(|path| playlist::name(path)) else {
                return Ok(None);
            };

            if self.width(&name, &self.formats.small)? <= list.width() - 24.0 {
                return Ok(None);
            }

            let row = layout::row(list, index, view.scroll);
            self.whole_name(&name, row, layout.title.right)?;

            return Ok(Some(part));
        }

        let Some(button) = layout.part(part) else {
            return Ok(None);
        };
        let (name, key) = match part {
            Part::Play if playback.stopped => ("Play", "Space"),
            Part::Play => ("Pause", "Space"),
            Part::Previous => ("Previous file", "P"),
            Part::Next => ("Next file", "N"),
            Part::Mute if view.muted => ("Unmute", "M"),
            Part::Mute => ("Mute", "M"),
            Part::Speed => ("Speed", "[ ]"),
            Part::Files => ("Files in this folder", "L"),
            Part::Tracks => ("Sound and subtitles", "T"),
            Part::FullScreen if view.full_screen => ("Leave full screen", "F"),
            Part::FullScreen => ("Full screen", "F"),
            _ => return Ok(None),
        };
        let name_width = self.width(name, &self.formats.small)?;
        let key_width = self.width(key, &self.formats.small)?;
        let width = name_width + 6.0 + key_width + 16.0;
        let rect = layout::tooltip(button, layout.stage, width);
        self.popup(rect, 4.0);
        let text = Rect {
            left: rect.left + 8.0,
            ..rect
        };
        self.text(name, &self.formats.small, text, TEXT, Align::Left);
        let text = Rect {
            left: rect.left + 8.0 + name_width + 6.0,
            ..rect
        };
        self.text(key, &self.formats.small, text, DIM, Align::Left);

        Ok(Some(part))
    }

    /// A popup with the whole of a name, on as many lines as it takes within `window_width`.
    pub(super) fn whole_name(&self, name: &str, row: Rect, window_width: f32) -> Result<Rect> {
        let mut metrics = DWRITE_TEXT_METRICS::default();

        // SAFETY: the layout copies the text, and `metrics` is writable.
        let text = unsafe {
            self.formats
                .small
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            let widest = window_width - 24.0;
            let text = self.fonts.CreateTextLayout(
                &self.units(name),
                &self.formats.small,
                widest,
                10_000.0,
            )?;
            // A file name often has no space to break at.
            text.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            text.GetMetrics(&mut metrics)?;
            text.SetMaxWidth(metrics.width.ceil())?;
            text.SetMaxHeight(metrics.height)?;

            text
        };
        let width = metrics.width.ceil() + 16.0;
        let height = metrics.height.ceil() + 6.0;
        let rect = layout::list_tooltip(row, width, height);
        self.popup(rect, 4.0);

        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.brush.SetColor(&TEXT);
            let origin = Vector2 {
                x: rect.left + 8.0,
                y: rect.top + 3.0,
            };
            self.context
                .DrawTextLayout(origin, &text, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        Ok(rect)
    }
}
