//! What the mouse does, over the client area and over the title bar that Windows asks about.

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::ui::{Drag, FirstClick, Grab};
use super::update::State;
use super::{App, DRAG_TIMER, IDLE_TIMER, TOOLTIP_TIMER};
use crate::frame;
use crate::input::{Command, VOLUME_STEP};
use crate::layout::{self, Kind, Layout, Part};
use crate::sys;

/// Milliseconds that the controls of a video stay after the mouse stops.
const IDLE: u32 = 2000;
const TOOLTIP: u32 = 500;
/// Rows that one notch of the wheel scrolls the list.
const WHEEL_ROWS: f32 = 2.0;

/// The caption button of a code of WM_NCHITTEST.
fn caption(code: WPARAM) -> Option<Part> {
    match code.0 as u32 {
        HTMINBUTTON => Some(Part::Minimize),
        HTMAXBUTTON => Some(Part::Maximize),
        HTCLOSE => Some(Part::Close),
        _ => None,
    }
}

impl App {
    /// Scrolls the tracks menu when the wheel turns over it. Returns false elsewhere.
    fn wheel_menu(&self, layout: &Layout, x: f32, y: f32, notches: f32) -> bool {
        let mut ui = self.ui.borrow_mut();

        if !ui.in_tracks() || !matches!(ui.choice(layout, x, y), Some((true, _))) {
            return false;
        }

        ui.scroll_menu(layout, -notches * WHEEL_ROWS * layout::LIST_ROW);

        true
    }

    /// A point of the client area in the units of the layout.
    fn units(&self, point: POINT) -> (f32, f32) {
        let scale = 96.0 / self.dpi();

        (point.x as f32 * scale, point.y as f32 * scale)
    }

    /// A point of the screen in the units of the layout.
    pub(super) fn screen_units(&self, mut point: POINT) -> (f32, f32) {
        // SAFETY: `point` is writable and the window is live.
        let _ = unsafe { ScreenToClient(self.window, &mut point) };

        self.units(point)
    }

    /// Asks for a message when the mouse leaves. Only while it is really there: otherwise Windows
    /// would say at once that it left.
    fn watch_leave(&self, title: bool) {
        if self.pointer_over().is_none() {
            return;
        }

        let mut watch = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: if title {
                TME_LEAVE | TME_NONCLIENT
            } else {
                TME_LEAVE
            },
            hwndTrack: self.window,
            dwHoverTime: 0,
        };
        // SAFETY: the structure is complete.
        unsafe { TrackMouseEvent(&mut watch).ok() };
    }

    /// Notes what the mouse is over, and starts the wait for its tooltip.
    fn hover(&self, part: Option<Part>, row: Option<usize>) {
        let changed = {
            let mut ui = self.ui.borrow_mut();
            // The number of the volume stays while its bar is dragged.
            let changed = (ui.hover != part || ui.list_hover != row)
                && !matches!(ui.grab, Some(Grab::Volume));
            ui.hover = part;
            ui.list_hover = row;

            if changed {
                ui.tooltip = None;
            }

            changed
        };

        if !changed {
            return;
        }

        match part {
            Some(_) => self.set_timer(TOOLTIP_TIMER, TOOLTIP),
            None => self.stop_timer(TOOLTIP_TIMER),
        }
    }

    fn stir(&self) {
        self.ui.borrow_mut().moved = true;
        self.set_timer(IDLE_TIMER, IDLE);
    }

    /// The row of the list at a height of the window.
    fn row_at(&self, layout: &Layout, y: f32) -> Option<usize> {
        let count = self.playlist.borrow().files.len();

        layout::row_at(layout.list?, y, self.ui.borrow().scroll, count)
    }

    pub(super) fn mouse_move(&self, lparam: LPARAM) {
        let (x, y) = self.units(frame::point(lparam));

        // Windows also sends this when the window changes under a mouse that rests.
        if self.ui.borrow().pointer == (x, y) {
            return;
        }

        let grab = {
            let mut ui = self.ui.borrow_mut();
            ui.pointer = (x, y);
            // Windows moves the pointer off the title bar before it says that the mouse is back.
            ui.over_title = false;

            ui.grab
        };
        self.watch_leave(false);
        let layout = self.layout();

        match grab {
            Some(Grab::Seek(mut drag)) => {
                if let Some(rect) = layout.part(Part::Seek) {
                    drag.fraction = layout::fraction(Part::Seek, rect, x);
                    self.ui.borrow_mut().grab = Some(Grab::Seek(drag));
                    self.drag_seek();
                }
            }
            Some(Grab::Volume) => self.drag_volume(&layout, x),
            Some(Grab::Picture {
                x: from_x,
                y: from_y,
                ..
            }) => {
                // SAFETY: a plain query.
                let slack = unsafe { GetSystemMetrics(SM_CXDRAG) } as f32;

                if (x - from_x).abs().max((y - from_y).abs()) > slack
                    && self.windowed.get().is_none()
                {
                    self.move_window();
                    return;
                }
            }
            Some(Grab::Button) | None => {}
        }

        let part = {
            let mut ui = self.ui.borrow_mut();

            match (ui.choice(&layout, x, y), ui.menu) {
                (Some((true, Some(index))), Some((kind, _))) => {
                    ui.highlight(kind, index);

                    Some(Part::Choice(index))
                }
                (Some((true, None)), _) => None,
                _ => layout.at(x, y),
            }
        };
        let row = match part {
            Some(Part::List) => self.row_at(&layout, y),
            _ => None,
        };
        self.hover(part, row);
        self.stir();
        self.refresh();
    }

    /// Lets Windows move the window with the mouse, as it does for the title bar.
    fn move_window(&self) {
        self.ui.borrow_mut().grab = None;
        let mut point = POINT::default();
        // SAFETY: `point` is writable. The capture is this thread's, and the message starts the
        // usual move of the window.
        unsafe {
            ReleaseCapture().ok();
            GetCursorPos(&mut point).ok();
            let place = (point.y << 16) | (point.x & 0xffff);
            SendMessageW(
                self.window,
                WM_NCLBUTTONDOWN,
                Some(WPARAM(HTCAPTION as usize)),
                Some(LPARAM(place as isize)),
            );
        }
    }

    /// Jumps to where the seek bar was dragged, or sets the timer for when it may.
    pub(super) fn drag_seek(&self) {
        let due = match &mut self.ui.borrow_mut().grab {
            Some(Grab::Seek(drag)) => drag.due(sys::now()),
            _ => return,
        };

        match due {
            Ok(fraction) => {
                self.stop_timer(DRAG_TIMER);
                self.seek_fraction(fraction);
            }
            Err(left) => self.set_timer(DRAG_TIMER, left),
        }
    }

    fn drag_volume(&self, layout: &Layout, x: f32) {
        if let Some(rect) = layout.part(Part::Volume) {
            let volume = layout::fraction(Part::Volume, rect, x) as f32;
            self.set_volume(volume, false);
            self.show_volume();
        }
    }

    pub(super) fn mouse_down(&self, lparam: LPARAM, double: bool) {
        if std::mem::take(&mut self.ui.borrow_mut().keys) {
            self.refresh();
            return;
        }

        let (x, y) = self.units(frame::point(lparam));
        let layout = self.layout();
        let in_menu = {
            let mut ui = self.ui.borrow_mut();
            let in_menu = ui.choice(&layout, x, y);
            ui.pointer = (x, y);
            // The ring of the keyboard goes when the mouse takes over.
            ui.focus = None;
            ui.tooltip = None;
            ui.menu_held = in_menu.and_then(|(_, index)| ui.action(index?));
            // Nobody can mean a button that is not to be seen.
            ui.update_held = if ui.shown {
                self.update.get()
            } else {
                State::None
            };

            if !double {
                ui.clicked = None;
            }

            in_menu
        };

        match in_menu.map(|(inside, _)| inside) {
            Some(true) => {
                self.hold(Grab::Button, None);
                return;
            }
            // A click beside the menu only closes it.
            Some(false) => {
                self.ui.borrow_mut().menu = None;
                self.refresh();
                return;
            }
            None => {}
        }

        let (kind, duration) = self.playing();
        let video = kind == Kind::Video;

        match layout.at(x, y) {
            Some(Part::Seek) => {
                if let (Some(rect), Some(_)) = (layout.part(Part::Seek), duration) {
                    let fraction = layout::fraction(Part::Seek, rect, x);
                    self.hold(Grab::Seek(Drag::at(fraction)), None);
                    self.drag_seek();
                }
            }
            Some(Part::Volume) => {
                self.hold(Grab::Volume, None);
                self.drag_volume(&layout, x);
            }
            Some(part) => self.hold(Grab::Button, Some(part)),
            None => {
                if double && video {
                    self.undo_click();
                    self.command(Command::FullScreen);
                }

                let click = video && !double;
                self.hold(Grab::Picture { x, y, click }, None);
            }
        }

        self.refresh();
    }

    /// A click on the picture plays or pauses at once. Returns what it did, for a double click to
    /// undo.
    fn click_picture(&self) {
        let ended = self.with_session(|session| {
            let state = session.shared.state();

            state.ended.then(|| state.position())
        });
        self.command(Command::TogglePlay);
        self.ui.borrow_mut().clicked = Some(match ended.flatten() {
            Some(end) => FirstClick::Replayed(end),
            None => FirstClick::Toggled,
        });
    }

    /// Undoes the first click of a double click, if it played or paused anything.
    fn undo_click(&self) {
        let clicked = self.ui.borrow_mut().clicked.take();

        match clicked {
            Some(FirstClick::Toggled) => self.command(Command::TogglePlay),
            Some(FirstClick::Replayed(end)) => {
                self.with_session(|session| session.back_to_end(end));
            }
            None => {}
        }
    }

    fn hold(&self, grab: Grab, pressed: Option<Part>) {
        {
            let mut ui = self.ui.borrow_mut();
            ui.grab = Some(grab);
            ui.pressed = pressed;
        }

        // SAFETY: the window is live.
        unsafe { SetCapture(self.window) };
    }

    pub(super) fn mouse_up(&self, lparam: LPARAM) {
        let (x, y) = self.units(frame::point(lparam));
        let layout = self.layout();
        // Taken before the capture goes, which clears them.
        let (grab, pressed) = {
            let mut ui = self.ui.borrow_mut();

            (ui.grab.take(), ui.pressed.take())
        };
        // SAFETY: fails only when this thread has no capture.
        unsafe { ReleaseCapture().ok() };

        match grab {
            Some(Grab::Seek(drag)) => {
                self.stop_timer(DRAG_TIMER);
                let fraction = layout
                    .part(Part::Seek)
                    .map_or(drag.fraction, |rect| layout::fraction(Part::Seek, rect, x));

                if let Some(fraction) = drag.release(fraction) {
                    self.seek_fraction(fraction);
                }
            }
            Some(Grab::Button) => match pressed {
                Some(part) if layout.at(x, y) != Some(part) => {}
                Some(Part::List) => {
                    if let Some(row) = self.row_at(&layout, y) {
                        self.start(row);
                    }
                }
                Some(Part::Update) => {
                    let seen = self.ui.borrow().update_held;
                    self.press_update(seen);
                }
                Some(part) => self.activate(part),
                // It went down in the menu.
                None => {
                    let index = {
                        let mut ui = self.ui.borrow_mut();
                        let index = ui.choice(&layout, x, y).and_then(|(_, index)| index);

                        index.filter(|index| !ui.in_tracks() || ui.released_on(*index))
                    };

                    if let Some(index) = index {
                        self.activate(Part::Choice(index));
                    }
                }
            },
            Some(Grab::Picture { click: true, .. }) if layout.at(x, y).is_none() => {
                self.click_picture();
            }
            Some(Grab::Volume) => self.drag_volume(&layout, x),
            Some(Grab::Picture { .. }) | None => {}
        }

        self.refresh();
    }

    pub(super) fn capture_lost(&self) {
        {
            let mut ui = self.ui.borrow_mut();
            ui.grab = None;
            ui.pressed = None;
        }

        self.refresh();
    }

    pub(super) fn mouse_left(&self) {
        let mut point = POINT::default();
        let mut window = RECT::default();

        // The mouse also "leaves" the client area for the title bar, which is still the window.
        // SAFETY: both are writable.
        let inside = unsafe {
            GetCursorPos(&mut point).is_ok()
                && GetWindowRect(self.window, &mut window).is_ok()
                && WindowFromPoint(point) == self.window
        };

        if inside || self.ui.borrow().grab.is_some() {
            return;
        }

        self.hover(None, None);
        {
            let mut ui = self.ui.borrow_mut();
            ui.moved = false;
            ui.over_title = false;
            // Not where any later move can be.
            ui.pointer = (-1.0, -1.0);
        }
        self.stop_timer(IDLE_TIMER);
        self.refresh();
    }

    pub(super) fn title_move(&self, code: WPARAM, lparam: LPARAM) {
        let place = self.screen_units(frame::point(lparam));

        if self.ui.borrow().pointer == place {
            return;
        }

        {
            let mut ui = self.ui.borrow_mut();
            ui.pointer = place;
            ui.over_title = true;
        }

        self.watch_leave(true);
        self.hover(caption(code), None);
        self.stir();
        self.refresh();
    }

    /// The caption buttons are drawn by Feather, so it presses them too. The capture makes sure that
    /// the release reaches Feather wherever it happens.
    pub(super) fn title_down(&self, code: WPARAM) -> Option<LRESULT> {
        let part = caption(code)?;
        self.hold(Grab::Button, Some(part));
        self.refresh();

        Some(LRESULT(0))
    }

    /// A release that Windows still reports for the title bar. With the capture, one comes as that
    /// of the client area.
    pub(super) fn title_up(&self, code: WPARAM) -> Option<LRESULT> {
        let pressed = self.ui.borrow_mut().pressed.take();

        if pressed.is_some() {
            self.ui.borrow_mut().grab = None;
            // SAFETY: fails only when this thread has no capture.
            unsafe { ReleaseCapture().ok() };
        }

        let part = caption(code);

        if let Some(part) = part.filter(|part| pressed == Some(*part)) {
            self.activate(part);
        }

        self.refresh();

        part.map(|_| LRESULT(0))
    }

    pub(super) fn wheel(&self, wparam: WPARAM, lparam: LPARAM) {
        let (x, y) = self.screen_units(frame::point(lparam));
        let notches = f32::from((wparam.0 >> 16) as i16) / WHEEL_DELTA as f32;
        let layout = self.layout();

        if self.wheel_menu(&layout, x, y, notches) {
            self.refresh();
            return;
        }

        let Some(list) = layout.list.filter(|list| list.contains(x, y)) else {
            self.command(Command::Volume(VOLUME_STEP * notches));
            return;
        };
        let count = self.playlist.borrow().files.len();
        {
            let mut ui = self.ui.borrow_mut();
            let scroll = ui.scroll - notches * WHEEL_ROWS * layout::LIST_ROW;
            ui.scroll = layout::clamp_scroll(list, scroll, count);
            ui.list_hover = layout::row_at(list, y, ui.scroll, count);
            ui.hover = Some(Part::List);
            ui.tooltip = None;
        }
        // Another row is under the mouse now, and its tooltip waits anew.
        self.set_timer(TOOLTIP_TIMER, TOOLTIP);
        self.stir();
        self.refresh();
    }

    pub(super) fn set_cursor_if_over(&self) {
        let Some(point) = self.pointer_over() else {
            return;
        };
        let (x, y) = self.units(point);
        let hidden = !self.ui.borrow().shown && !self.layout().title.contains(x, y);
        // SAFETY: the standard arrow always exists.
        unsafe {
            let arrow = LoadCursorW(None, IDC_ARROW).ok();
            SetCursor(if hidden { None } else { arrow });
        }
    }

    /// Whether WM_SETCURSOR asks for the cursor over a video whose controls are hidden.
    pub(super) fn hides_cursor(&self, lparam: LPARAM) -> bool {
        u32::from(lparam.0 as u16) == HTCLIENT && !self.ui.borrow().shown
    }
}
