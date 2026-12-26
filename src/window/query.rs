//! Answers `scripts/drive.ps1`, which drives the window and checks what happens. It only reads.

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};

use super::App;
use crate::layout::{self, Kind, Layout, MenuKind, Part, Rect, SPEEDS};

/// The number of a part, as `drive.ps1` knows it.
fn number(part: Part) -> isize {
    match part {
        Part::Minimize => 1,
        Part::Maximize => 2,
        Part::Close => 3,
        Part::Seek => 4,
        Part::Play => 5,
        Part::Previous => 6,
        Part::Next => 7,
        Part::Mute => 8,
        Part::Volume => 9,
        Part::Time => 10,
        Part::Speed => 11,
        Part::Files => 12,
        Part::FullScreen => 13,
        Part::Open => 14,
        Part::List => 15,
        Part::Tracks => 16,
        Part::Update => 17,
        Part::Choice(index) => 100 + index as isize,
        Part::Recent(index) => 1000 + index as isize,
    }
}

impl App {
    /// Where a choice of the open menu is, when it is in view.
    fn choice_rectangle(&self, layout: &Layout, kind: MenuKind, index: usize) -> Option<Rect> {
        match kind {
            MenuKind::Speed => {
                let menu = layout::menu(layout.part(Part::Speed)?, layout.stage.bottom);

                (index < SPEEDS.len()).then(|| layout::menu_item(menu, index))
            }
            MenuKind::Tracks => {
                let rows = self.rows();
                let menu =
                    layout::tracks_menu(layout.part(Part::Tracks)?, layout.stage.bottom, &rows);
                let scroll = self.ui.borrow().menu_scroll;
                let row =
                    (index < rows.len()).then(|| layout::tracks_row(menu, &rows, index, scroll))?;
                let view = layout::tracks_view(menu);

                (row.top >= view.top - 0.5 && row.bottom <= view.bottom + 0.5).then_some(row)
            }
        }
    }

    /// The rectangle of a part in client pixels, as x, y, width and height of 16 bits each. Zero
    /// when the part is not there.
    fn rectangle(&self, wanted: isize) -> isize {
        let layout = self.layout();
        let open = self.ui.borrow().menu;
        let rect = match open {
            Some((kind, _)) if (100..1000).contains(&wanted) => {
                self.choice_rectangle(&layout, kind, wanted as usize - 100)
            }
            _ => layout
                .parts
                .iter()
                .find(|(part, _)| number(*part) == wanted)
                .map(|(_, rect)| *rect),
        };
        rect.map_or(0, |rect| self.pixels(rect))
    }

    /// Words that the latest present drew: the subtitle (0), the tracks menu (1), the recent files
    /// (2), the label (3) or the update button (4).
    fn drawn_text(&self, which: usize) -> String {
        let drawn = self
            .renderer
            .borrow()
            .as_ref()
            .and_then(|renderer| renderer.drawn())
            .unwrap_or_default();

        match which {
            0 => drawn.report.subtitle,
            1 => drawn.report.menu,
            2 => drawn.report.recent,
            4 => drawn.report.update,
            _ => drawn.report.label,
        }
    }

    /// Where the latest present drew the subtitle (0) and the picture (1), in client pixels.
    fn drawn_box(&self, which: isize) -> isize {
        let drawn = self
            .renderer
            .borrow()
            .as_ref()
            .and_then(|renderer| renderer.drawn())
            .unwrap_or_default();

        match which {
            0 if drawn.report.subtitle.is_empty() => 0,
            0 => self.pixels(drawn.report.subtitle_box),
            _ => self.pixels(drawn.report.picture),
        }
    }

    /// A rectangle as x, y, width and height of 16 bits each.
    fn pixels(&self, rect: Rect) -> isize {
        let scale = self.dpi() / 96.0;
        let pixels = |value: f32| (value * scale).round().max(0.0) as isize;

        pixels(rect.left)
            | pixels(rect.top) << 16
            | pixels(rect.width()) << 32
            | pixels(rect.height()) << 48
    }

    pub(super) fn answer_query(&self, what: WPARAM, which: LPARAM) -> LRESULT {
        // One UTF-16 unit of a drawn text: the text in the upper bits of `which`, the place in the
        // lower 16. -1 past its end.
        match what.0 {
            7 => return LRESULT(self.rectangle(which.0)),
            21 => {
                let text = self.drawn_text(which.0 as usize >> 16);
                let unit = text.encode_utf16().nth(which.0 as usize & 0xffff);

                return LRESULT(unit.map_or(-1, |unit| unit as isize));
            }
            22 => return LRESULT(self.drawn_box(which.0)),
            _ => {}
        }

        let (kind, duration) = self.playing();
        let mut position = 0.0;
        let mut picture = 0.0;
        let mut flags = 0;

        if let Some(session) = self.session.borrow().as_ref() {
            let state = session.shared.state();
            position = state.position();
            picture = state.picture_time;
            flags |= isize::from(state.paused) | isize::from(state.ended) << 1;
            flags |= isize::from(state.message.is_some()) << 8;
        }

        let ui = self.ui.borrow();
        flags |= isize::from(self.muted.get()) << 2
            | isize::from(self.windowed.get().is_some()) << 3
            | isize::from(ui.list) << 4
            | isize::from(ui.menu.is_some()) << 5
            | isize::from(ui.shown) << 6
            | isize::from(ui.label.is_some()) << 7
            | isize::from(ui.time_left) << 9
            | isize::from(self.maximized()) << 10;
        let playlist = self.playlist.borrow();
        let drawn = self
            .renderer
            .borrow()
            .as_ref()
            .and_then(|renderer| renderer.drawn())
            .unwrap_or_default();
        let (mut gain, mut presented, mut running, mut picture_drawn) = (0.0, false, false, -1);

        if let Some(session) = self.session.borrow().as_ref() {
            let state = session.shared.state();
            gain = state.gain;
            presented = state.message.is_some() && state.presented == state.message;
            running = state.clock.running;

            if let Some(time) = drawn.picture.filter(|_| drawn.serial == state.serial) {
                picture_drawn = (time * 1000.0).round() as isize;
            }
        }

        LRESULT(match what.0 {
            1 => (position * 1000.0).round() as isize,
            2 => flags,
            3 => (self.volume.get() * 100.0).round() as isize,
            4 => (self.speed.get() * 100.0).round() as isize,
            5 => playlist.current as isize,
            6 => playlist.files.len() as isize,
            8 => ui.focus.map_or(0, number),
            9 => match kind {
                Kind::Empty => 0,
                Kind::Opening => 1,
                Kind::Video => 2,
                Kind::Music => 3,
            },
            10 => (duration.unwrap_or(0.0) * 1000.0).round() as isize,
            11 => ui.scroll.round() as isize,
            12 => ui.tooltip.map_or(0, number),
            13 => (picture * 1000.0).round() as isize,
            // From here on: what is on the screen, and what the sound thread does.
            14 => (drawn.controls * 100.0).round() as isize,
            15 => (gain * 1000.0).round() as isize,
            16 => picture_drawn,
            17 => drawn.report.tooltip.map_or(0, number),
            18 => isize::from(presented),
            19 => drawn.scroll.round() as isize,
            20 => isize::from(running),
            _ => -1,
        })
    }
}
