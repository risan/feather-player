//! What opens over everything else: the menus of the buttons, and the tooltips.

use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::Result;
use windows_numerics::Vector2;

use super::tools::*;
use super::{Painter, Report, Scene, View};
use crate::layout::{self, Layout, Part, Rect, Row, SPEEDS};
use crate::playlist;

/// The space around the sheet of the keys and within it, between its columns, and between a key and
/// what it does.
const KEYS_MARGIN: f32 = 4.0;
const KEYS_PADDING: f32 = 12.0;
const KEYS_GAP: f32 = 16.0;
const KEY_GAP: f32 = 10.0;
const KEYS_ROW: f32 = 22.0;
/// The columns of the sheet, the more important keys first. All three fit a fresh window.
const KEYS: [[(&str, &str); 8]; 3] = [
    [
        ("Space, K", "Play or pause"),
        ("\u{2190} \u{2192}", "Jump 5 seconds"),
        ("Ctrl \u{2190} \u{2192}", "Jump 60 seconds"),
        ("Home, End", "Start, near the end"),
        ("0 to 9", "Tenths of the file"),
        ("Shift N, P", "Next, previous chapter"),
        ("Ctrl O, V, W", "File, link, close"),
        (", .", "One picture back, on"),
    ],
    [
        ("\u{2191} \u{2193}", "Volume, or wheel"),
        ("M", "Mute"),
        ("F", "Full screen"),
        ("N, P", "Next, previous file"),
        ("L", "Files in this folder"),
        ("[ ]", "Slower, faster"),
        ("Ctrl T", "Always on top"),
        ("Ctrl S", "Save the picture"),
    ],
    [
        ("T", "Sound and subtitles"),
        ("S, A", "Next subtitles, sound"),
        ("R", "Repeat"),
        ("G, H", "Subtitles earlier, later"),
        ("Shift G, H", "Sound earlier, later"),
        ("Backspace", "Normal speed"),
        ("Esc", "Close or leave"),
        ("F1", "These keys"),
    ],
];

/// The sheet as text, for a screen reader.
pub fn keys_text() -> String {
    let lines: Vec<String> = KEYS
        .iter()
        .flatten()
        .map(|(key, does)| format!("{key}: {does}"))
        .collect();

    lines.join("\n")
}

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
    pub(super) fn tooltip(&self, scene: &Scene, report: &mut Report) -> Result<Option<Part>> {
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
        let volume;
        let on = match part {
            Part::Play => !playback.stopped,
            Part::Mute => view.muted,
            Part::Time => view.time_left,
            _ => view.full_screen,
        };
        let (name, key) = match (part, layout::words(part, on)) {
            (Part::Volume, (_, key)) => {
                volume = layout::volume_text(view.volume, view.muted);
                (volume.as_str(), key)
            }
            // Without a length it only says where the file is.
            (Part::Time, _) if playback.duration.is_none() || !layout.length => return Ok(None),
            (Part::Update, _) if !view.update_hint.is_empty() => (view.update_hint, ""),
            // These say it themselves.
            (Part::Seek | Part::Open | Part::Minimize | Part::Maximize | Part::Close, _)
            | (_, ("", _)) => return Ok(None),
            (_, words) => words,
        };
        let name_width = self.width(name, &self.formats.small)?;
        let key_width = match key {
            "" => 0.0,
            key => 6.0 + self.width(key, &self.formats.small)?,
        };
        let width = name_width + key_width + 16.0;
        let rect = match part {
            Part::Update => layout::title_tooltip(button, layout.title.right, width),
            _ => layout::tooltip(button, layout.stage, width),
        };
        report.words = name.into();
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

    /// The sheet of what the keys do. A low window cuts the last rows, a narrow one the last columns.
    pub(super) fn keys(&self, layout: &Layout, report: &mut Report) -> Result<()> {
        // SAFETY: the target of this drawing is set.
        let window = unsafe { self.context.GetSize() };
        let top = layout.title.bottom + KEYS_MARGIN;
        let room = window.height - top - KEYS_MARGIN - 2.0 * KEYS_PADDING;
        let rows = ((room / KEYS_ROW) as usize).min(KEYS[0].len());
        let format = &self.formats.small;
        let mut width = 2.0 * KEYS_PADDING;
        let mut columns = Vec::new();

        for column in &KEYS {
            let mut widths = [0.0_f32; 2];

            for (key, does) in &column[..rows] {
                widths[0] = widths[0].max(self.width(key, format)?);
                widths[1] = widths[1].max(self.width(does, format)?);
            }

            let gap = if columns.is_empty() { 0.0 } else { KEYS_GAP };
            let wider = width + gap + widths[0] + KEY_GAP + widths[1];

            if wider > window.width - 2.0 * KEYS_MARGIN {
                break;
            }

            columns.push((width - 2.0 * KEYS_PADDING + gap, widths[0], column));
            width = wider;
        }

        let height = rows as f32 * KEYS_ROW + 2.0 * KEYS_PADDING;
        let sheet = Rect::new(
            ((window.width - width) / 2.0).round(),
            (top + (window.height - KEYS_MARGIN - top - height) / 2.0).round(),
            width,
            height,
        );
        // A popup lets a little through, which would disturb this much text.
        self.round(sheet, 7.0, BACKGROUND);
        self.popup(sheet, 7.0);

        for (left, key_width, column) in columns {
            for (index, (key, does)) in column[..rows].iter().enumerate() {
                let row = Rect::new(
                    sheet.left + KEYS_PADDING + left,
                    sheet.top + KEYS_PADDING + index as f32 * KEYS_ROW,
                    sheet.width(),
                    KEYS_ROW,
                );
                self.text(key, format, row, TEXT, Align::Left);
                let row = Rect {
                    left: row.left + key_width + KEY_GAP,
                    ..row
                };
                self.text(does, format, row, DIM, Align::Left);
                report.keys += &format!("{key}|{does}\n");
            }
        }

        Ok(())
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
