//! What the mouse does, over the client area and over the title bar that Windows asks about.

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::ui::action_of;
use super::update::State;
use super::{App, DRAG_TIMER, Drag, FirstClick, Grab, IDLE_TIMER, LABEL_TIMER, TOOLTIP_TIMER};
use crate::input::{Command, VOLUME_STEP};
use crate::layout::{self, Kind, Layout, MenuKind, Part, SPEEDS};
use crate::sys;

/// Milliseconds that the controls of a video stay after the mouse stops.
const IDLE: u32 = 2000;
const TOOLTIP: u32 = 500;
/// Rows that one notch of the wheel scrolls the list.
const WHEEL_ROWS: f32 = 2.0;

fn low_high(lparam: LPARAM) -> (i32, i32) {
    (
        i32::from(lparam.0 as i16),
        i32::from((lparam.0 >> 16) as i16),
    )
}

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
    /// Whether a point is in the open menu, and the choice of it there.
    fn choice(&self, layout: &Layout, kind: MenuKind, x: f32, y: f32) -> (bool, Option<usize>) {
        let button = match kind {
            MenuKind::Speed => Part::Speed,
            MenuKind::Tracks => Part::Tracks,
        };
        let Some(button) = layout.part(button) else {
            return (false, None);
        };

        match kind {
            MenuKind::Speed => {
                let menu = layout::menu(button, layout.stage.bottom);
                let index =
                    (0..SPEEDS.len()).find(|index| layout::menu_item(menu, *index).contains(x, y));

                (menu.contains(x, y), index)
            }
            MenuKind::Tracks => {
                let rows = self.rows();
                let menu = layout::tracks_menu(button, layout.stage.bottom, &rows);
                let scroll = self.ui.borrow().menu_scroll;
                let index = layout::tracks_item_at(menu, &rows, x, y, scroll);

                (menu.contains(x, y), index)
            }
        }
    }

    /// Scrolls the tracks menu when the wheel turns over it. Returns false elsewhere.
    fn wheel_menu(&self, layout: &Layout, x: f32, y: f32, notches: f32) -> bool {
        let open = matches!(self.ui.borrow().menu, Some((MenuKind::Tracks, _)));
        let Some(button) = layout.part(Part::Tracks).filter(|_| open) else {
            return false;
        };
        let rows = self.rows();
        let menu = layout::tracks_menu(button, layout.stage.bottom, &rows);

        if !menu.contains(x, y) {
            return false;
        }

        let mut ui = self.ui.borrow_mut();
        let scroll = ui.menu_scroll - notches * WHEEL_ROWS * layout::LIST_ROW;
        ui.menu_scroll = layout::clamp_menu_scroll(menu, &rows, scroll);

        true
    }

    fn point(&self, x: i32, y: i32) -> (f32, f32) {
        let scale = 96.0 / self.dpi();

        (x as f32 * scale, y as f32 * scale)
    }

    fn client_point(&self, lparam: LPARAM) -> (f32, f32) {
        let (x, y) = low_high(lparam);

        self.point(x, y)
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
            let changed = ui.hover != part || ui.list_hover != row;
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

    pub(super) fn mouse_move(&self, lparam: LPARAM) {
        let (x, y) = self.client_point(lparam);

        // Windows also sends this when the window changes under a mouse that rests.
        if self.ui.borrow().pointer == (x, y) {
            return;
        }

        self.ui.borrow_mut().pointer = (x, y);
        self.watch_leave(false);
        let layout = self.layout();
        let grab = self.ui.borrow().grab;

        // Windows moves the pointer off the title bar before it says that the mouse is back.
        self.ui.borrow_mut().over_title = false;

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

        let open = self.ui.borrow().menu.map(|(kind, _)| kind);
        let menu = open.map(|kind| self.choice(&layout, kind, x, y));
        let row = {
            let ui = self.ui.borrow();
            layout.list.and_then(|list| {
                layout::row_at(list, y, ui.scroll, self.playlist.borrow().files.len())
            })
        };
        let part = match menu {
            Some((true, index)) => index.map(Part::Choice),
            _ => layout.at(x, y),
        };

        match (part, open) {
            (Some(Part::Choice(index)), Some(MenuKind::Tracks)) => {
                let rows = self.rows();
                self.ui.borrow_mut().highlight(&rows, index);
            }
            (Some(Part::Choice(index)), Some(kind)) => {
                self.ui.borrow_mut().menu = Some((kind, index));
            }
            _ => {}
        }

        self.hover(part, row.filter(|_| part == Some(Part::List)));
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
        }
    }

    pub(super) fn mouse_down(&self, lparam: LPARAM, double: bool) {
        let (x, y) = self.client_point(lparam);
        let layout = self.layout();
        let open = self.ui.borrow().menu.map(|(kind, _)| kind);
        let in_menu = open.map(|kind| self.choice(&layout, kind, x, y));
        let held = match (open, in_menu) {
            (Some(MenuKind::Tracks), Some((_, Some(index)))) => action_of(&self.rows(), index),
            _ => None,
        };
        {
            let mut ui = self.ui.borrow_mut();
            ui.pointer = (x, y);
            // The ring of the keyboard goes when the mouse takes over.
            ui.focus = None;
            ui.tooltip = None;
            ui.menu_held = held;
            // Nobody can mean a button that is not to be seen.
            ui.update_held = if ui.shown {
                self.update.get()
            } else {
                State::None
            };

            if !double {
                ui.clicked = None;
            }
        }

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

        let video = self.playing().0 == Kind::Video;

        match layout.at(x, y) {
            Some(Part::Seek) => {
                if let (Some(rect), Some(_)) = (layout.part(Part::Seek), self.playing().1) {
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
        let ended = self.session.borrow().as_ref().and_then(|session| {
            let state = session.shared.state();

            state.ended.then(|| state.position())
        });
        self.command(Command::TogglePlay);
        self.ui.borrow_mut().clicked = Some(match ended {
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
                if let Some(session) = self.session.borrow().as_ref() {
                    session.back_to_end(end);
                }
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
        let (x, y) = self.client_point(lparam);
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
            Some(Grab::Button) => {
                let menu_open = self.ui.borrow().menu.is_some();

                if menu_open && pressed.is_none() {
                    let open = self.ui.borrow().menu.map(|(kind, _)| kind);

                    let index = open.and_then(|kind| self.choice(&layout, kind, x, y).1);
                    let chooses = index.filter(|index| {
                        open != Some(MenuKind::Tracks) || {
                            let rows = self.rows();
                            self.ui.borrow_mut().released_on(&rows, *index)
                        }
                    });

                    if let Some(index) = chooses {
                        self.activate(Part::Choice(index));
                    }
                } else if let Some(part) = pressed.filter(|part| layout.at(x, y) == Some(*part)) {
                    if part == Part::List {
                        let count = self.playlist.borrow().files.len();
                        let scroll = self.ui.borrow().scroll;
                        let row = layout
                            .list
                            .and_then(|list| layout::row_at(list, y, scroll, count));

                        if let Some(row) = row {
                            self.start(row);
                        }
                    } else if part == Part::Update {
                        let seen = self.ui.borrow().update_held;
                        self.press_update(seen);
                    } else {
                        self.activate(part);
                    }
                }
            }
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
        let (x, y) = low_high(lparam);
        let mut point = POINT { x, y };
        // SAFETY: `point` is writable.
        let _ = unsafe { ScreenToClient(self.window, &mut point) };
        let place = self.point(point.x, point.y);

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
        let (x, y) = low_high(lparam);
        let mut point = POINT { x, y };
        // SAFETY: `point` is writable.
        let _ = unsafe { ScreenToClient(self.window, &mut point) };
        let (x, y) = self.point(point.x, point.y);
        let notches = f32::from((wparam.0 >> 16) as i16) / WHEEL_DELTA as f32;
        let layout = self.layout();

        if self.wheel_menu(&layout, x, y, notches) {
            self.refresh();
            return;
        }

        match layout.list.filter(|list| list.contains(x, y)) {
            Some(list) => {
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
            }
            None => {
                self.stop_timer(LABEL_TIMER);
                self.command(Command::Volume(VOLUME_STEP * notches));
            }
        }

        self.refresh();
    }

    pub(super) fn set_cursor_if_over(&self) {
        let Some(point) = self.pointer_over() else {
            return;
        };
        let (x, y) = self.point(point.x, point.y);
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
