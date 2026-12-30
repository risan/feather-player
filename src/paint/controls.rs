//! The title bar and the controls at the bottom.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::core::Result;

use super::tools::*;
use super::{Painter, Report, Scene, View};
use crate::chapters;
use crate::layout::{self, Layout, MenuKind, Part, Rect, Situation};

/// The least width between two marks of chapters.
const CHAPTER_ROOM: f32 = 6.0;

impl Painter {
    pub(super) fn title_bar(
        &self,
        view: &View,
        layout: &Layout,
        opacity: f32,
        report: &mut Report,
    ) {
        if opacity <= 0.0 {
            return;
        }

        if layout.solid_title {
            self.fill(layout.title, BACKGROUND);
        } else {
            let shaded = Rect {
                bottom: 84.0,
                ..layout.title
            };
            self.gradient(&self.top_shade, shaded, opacity);
        }

        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(opacity) };
        let name = match view.name.as_str() {
            "" => "Feather Player",
            name => name,
        };
        let colour = if layout.solid_title { TITLE } else { WHITE };
        let text = Rect {
            left: 12.0,
            right: layout.title_end - 8.0,
            ..layout.title
        };
        self.text(name, &self.formats.small, text, colour, Align::Left);

        for (part, glyph) in [
            (Part::Minimize, "\u{e921}"),
            (
                Part::Maximize,
                if view.maximized {
                    "\u{e923}"
                } else {
                    "\u{e922}"
                },
            ),
            (Part::Close, "\u{e8bb}"),
        ] {
            let Some(rect) = layout.part(part) else {
                continue;
            };

            if view.hover == Some(part) {
                let back = match part {
                    Part::Close if view.pressed == Some(part) => colour_of_close(0xb0),
                    Part::Close => colour_of_close(0xff),
                    _ if view.pressed == Some(part) => colour_of_hover(0x2e),
                    _ => colour_of_hover(0x1a),
                };
                self.fill(rect, back);
            }

            self.text(glyph, &self.formats.small_icon, rect, WHITE, Align::Middle);
        }

        if let (Some(rect), Some((words, usable))) = (layout.part(Part::Update), &view.update) {
            self.update_button(view, rect, words, *usable);
            report.update.clone_from(words);
        }

        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(1.0) };
    }

    fn update_button(&self, view: &View, rect: Rect, words: &str, usable: bool) {
        let button = Rect {
            left: rect.left + 4.0,
            top: rect.top + 5.0,
            right: rect.right - 4.0,
            bottom: rect.bottom - 5.0,
        };
        let (back, ink) = match view.hover == Some(Part::Update) {
            _ if !usable => (colour(0xe9a44c40), WHITE),
            true => (ACCENT_HOVER, ACCENT_INK),
            false => (ACCENT, ACCENT_INK),
        };
        self.round(button, 5.0, back);
        self.text(words, &self.formats.heading, button, ink, Align::Middle);

        if view.focus == Some(Part::Update) {
            self.ring(button);
        }
    }

    /// The focus ring of a button that has the accent colour itself.
    pub(super) fn ring(&self, button: Rect) {
        let ring = Rect {
            left: button.left - 3.0,
            top: button.top - 3.0,
            right: button.right + 3.0,
            bottom: button.bottom + 3.0,
        };
        self.outline(ring, 7.0, TEXT, 2.0);
    }

    /// The back of a button, as the mouse and the keyboard leave it, and the focus ring.
    fn button(&self, view: &View, part: Part, rect: Rect, on: bool) {
        let back = if view.pressed == Some(part) && view.hover == Some(part) {
            Some(colour_of_hover(0x2e))
        } else if on {
            Some(colour_of_hover(0x1f))
        } else {
            (view.hover == Some(part)).then(|| colour_of_hover(0x14))
        };

        if let Some(back) = back {
            self.round(rect, 5.0, back);
        }

        if view.focus == Some(part) {
            self.outline(rect, 5.0, ACCENT, 2.0);
        }
    }

    pub(super) fn controls(&self, scene: &Scene, opacity: f32, report: &mut Report) -> Result<()> {
        let Scene {
            view,
            playback,
            layout,
            ..
        } = *scene;
        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(opacity) };
        let situation = Situation {
            current: view.current,
            count: view.files.paths.len(),
            position: playback.position,
            duration: playback.duration,
            failed: playback.failed,
        };

        for (part, rect) in &layout.parts {
            let (part, rect) = (*part, *rect);

            match part {
                Part::Seek => self.seek_bar(scene, rect, report)?,
                Part::Play | Part::Previous | Part::Next => {
                    let (glyph, format) = match part {
                        Part::Previous => (self.glyphs.previous, &self.formats.icon),
                        Part::Next => (self.glyphs.next, &self.formats.icon),
                        _ if playback.stopped => (self.glyphs.play, &self.formats.large_icon),
                        _ => (self.glyphs.pause, &self.formats.large_icon),
                    };
                    let colour = self.dimmable(view, part, rect, false, &situation);
                    self.text(glyph, format, rect, colour, Align::Middle);
                }
                Part::Mute => {
                    self.button(view, part, rect, false);
                    let glyph = match view.volume {
                        _ if view.muted => "\u{e74f}",
                        volume if volume <= 0.0 => "\u{e992}",
                        volume if volume < 0.5 => "\u{e993}",
                        _ => "\u{e767}",
                    };
                    self.text(glyph, &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::Volume => self.volume_bar(view, rect),
                Part::Time => {
                    self.button(view, part, rect, false);
                    let shown = view
                        .drag
                        .zip(playback.duration)
                        .map_or(playback.position, |(at, duration)| at * duration);
                    let duration = playback.duration.filter(|_| layout.length);
                    let (position, rest) = layout::time_text(shown, duration, view.time_left);
                    let split = rect.left + 4.0 + self.width(&position, &self.formats.body)?;
                    let first = Rect {
                        left: rect.left + 4.0,
                        ..rect
                    };
                    self.text(&position, &self.formats.body, first, TEXT, Align::Left);
                    let second = Rect {
                        left: split,
                        ..rect
                    };
                    let dim = colour(0xffffffa0);
                    self.text(&rest, &self.formats.body, second, dim, Align::Left);
                }
                Part::Speed => {
                    let on = matches!(view.menu, Some((MenuKind::Speed, _)));
                    let colour = self.dimmable(view, part, rect, on, &situation);
                    let text = layout::speed_text(view.speed);
                    self.text(&text, &self.formats.body, rect, colour, Align::Middle);
                }
                Part::Files => {
                    self.button(view, part, rect, view.list);
                    self.text("\u{e8fd}", &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::Tracks => {
                    let on = matches!(view.menu, Some((MenuKind::Tracks, _)));
                    self.button(view, part, rect, on);
                    self.text("\u{e7f0}", &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::FullScreen => {
                    self.button(view, part, rect, false);
                    let glyph = if view.full_screen {
                        "\u{e73f}"
                    } else {
                        "\u{e740}"
                    };
                    self.text(glyph, &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::Minimize
                | Part::Maximize
                | Part::Close
                | Part::Update
                | Part::Open
                | Part::List
                | Part::Choice(_)
                | Part::Recent(_) => {}
            }
        }

        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(1.0) };

        Ok(())
    }

    /// Draws the back of a button that may be dimmed, and returns the colour of its glyph.
    fn dimmable(
        &self,
        view: &View,
        part: Part,
        rect: Rect,
        on: bool,
        situation: &Situation,
    ) -> D2D1_COLOR_F {
        if layout::usable(part, situation) {
            self.button(view, part, rect, on);
            return WHITE;
        }

        colour(0xffffff59)
    }

    fn seek_bar(&self, scene: &Scene, rect: Rect, report: &mut Report) -> Result<()> {
        let Scene {
            view,
            playback,
            layout,
            ..
        } = *scene;
        let (start, length) = layout::track(Part::Seek, rect);
        let top = rect.top + 10.0;
        let bar = |from: f32, to: f32| Rect::new(start + from, top, (to - from).max(0.0), 4.0);

        let Some(duration) = playback.duration.filter(|duration| *duration > 0.0) else {
            self.round(bar(0.0, length), 2.0, colour(0xffffff30));
            return Ok(());
        };

        let played = view
            .drag
            .unwrap_or(playback.position / duration)
            .clamp(0.0, 1.0) as f32
            * length;
        self.round(bar(0.0, length), 2.0, colour(0xffffff66));
        let pointed = view
            .pointer
            .map(|pointer| layout::fraction(Part::Seek, rect, pointer));

        if let Some(pointed) = pointed {
            self.fill(bar(played, pointed as f32 * length), colour(0xffffff70));
        }

        self.round(bar(0.0, played), 2.0, ACCENT);
        // A gap in the bar where a chapter starts, unless it would leave only crumbs.
        let mut last = 0.0;

        for chapter in playback.chapters.iter() {
            let at = (chapter.start / duration) as f32 * length;

            if at - last >= CHAPTER_ROOM && length - at >= CHAPTER_ROOM {
                self.fill(bar(at - 1.0, at + 1.0), colour(0x000000e0));
                last = at;
            }
        }

        if view.focus == Some(Part::Seek) {
            self.outline(
                Rect::new(rect.left + 6.0, top - 6.0, rect.width() - 12.0, 16.0),
                5.0,
                ACCENT,
                2.0,
            );
        }

        if pointed.is_some() || view.focus == Some(Part::Seek) {
            self.dot(start + played, top + 2.0, 6.0, WHITE);
        }

        if let Some(pointed) = pointed {
            let mut text = layout::clock_text(pointed * duration);

            if let Some(chapter) = chapters::at(&playback.chapters, pointed * duration) {
                text = format!("{text}  {}", playback.chapters[chapter].name);
            }

            let width = self.width(&text, &self.formats.small)? + 14.0;
            let width = width.min(layout.stage.width() - 4.0);
            let left = (start + pointed as f32 * length - width / 2.0)
                .clamp(layout.stage.left + 2.0, layout.stage.right - width - 2.0);
            let pill = Rect::new(left, top - 26.0, width, 20.0);
            self.pill(&text, &self.formats.small, pill, WHITE);
            report.place = text;
        }

        Ok(())
    }

    fn volume_bar(&self, view: &View, rect: Rect) {
        let (start, length) = layout::track(Part::Volume, rect);
        let middle = (rect.top + rect.bottom) / 2.0;
        let filled = if view.muted {
            0.0
        } else {
            view.volume * length
        };
        self.round(
            Rect::new(start, middle - 2.0, length, 4.0),
            2.0,
            colour(0xffffff66),
        );
        self.round(Rect::new(start, middle - 2.0, filled, 4.0), 2.0, WHITE);

        if view.focus == Some(Part::Volume) {
            self.outline(rect, 5.0, ACCENT, 2.0);
        }

        if view.hover == Some(Part::Volume) || view.focus == Some(Part::Volume) {
            self.dot(start + filled, middle, 6.0, WHITE);
        }
    }
}
