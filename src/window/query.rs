//! Answers `scripts/drive.ps1`, which drives the window and checks what happens. It only reads.

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};

use super::App;
use crate::layout::{self, Kind, Part, SPEEDS};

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
        Part::Choice(index) => 20 + index as isize,
    }
}

impl App {
    /// The rectangle of a part in client pixels, as x, y, width and height of 16 bits each. Zero
    /// when the part is not there.
    fn rectangle(&self, wanted: isize) -> isize {
        let layout = self.layout();
        let menu = layout
            .part(Part::Speed)
            .filter(|_| self.ui.borrow().menu.is_some())
            .map(|button| layout::menu(button, layout.stage.bottom));
        let rect = match menu {
            Some(menu) if wanted >= 20 => (0..SPEEDS.len())
                .find(|index| number(Part::Choice(*index)) == wanted)
                .map(|index| layout::menu_item(menu, index)),
            _ => layout
                .parts
                .iter()
                .find(|(part, _)| number(*part) == wanted)
                .map(|(_, rect)| *rect),
        };
        let Some(rect) = rect else {
            return 0;
        };
        let scale = self.dpi() / 96.0;
        let pixels = |value: f32| (value * scale).round().max(0.0) as isize;

        pixels(rect.left)
            | pixels(rect.top) << 16
            | pixels(rect.width()) << 32
            | pixels(rect.height()) << 48
    }

    pub(super) fn answer_query(&self, what: WPARAM, which: LPARAM) -> LRESULT {
        if what.0 == 7 {
            return LRESULT(self.rectangle(which.0));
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
            17 => drawn.tooltip.map_or(0, number),
            18 => isize::from(presented),
            19 => drawn.scroll.round() as isize,
            20 => isize::from(running),
            _ => -1,
        })
    }
}
