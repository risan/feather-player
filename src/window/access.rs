//! What a screen reader sees of the window, through UI Automation. The window draws itself, so Windows
//! cannot tell what is in it. All of this, and the library of Windows for it, waits until a program
//! asks.
//!
//! An element holds no state: it looks at the window each time it is asked. Windows asks on the thread
//! of the window, because the elements are bound to it, and may do so while the window waits for
//! another program. While the window is changing something itself, they answer that it takes too long.
//! What an element is told to do waits in a queue until the window gets its next message.

// The names that Windows has for them.
#![allow(non_upper_case_globals)]

use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::{VARIANT, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GWLP_USERDATA, GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, PostMessageW,
};
use windows::core::{BOOL, BSTR, Error, HRESULT, IUnknown, Interface, PCWSTR, Result, implement};
use windows_core::IUnknownImpl;

use super::{ACCESS, App, query};
use crate::chapters;
use crate::input::{SEEK_STEP, VOLUME_STEP, tab_order};
use crate::layout::{self, Action, MenuKind, Part, Rect, Row, SPEEDS};
use crate::sys::Com;
use crate::{paint, playlist};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    /// What plays, or what is wrong with it.
    Playing,
    /// The sheet of what the keys do.
    Keys,
    Part(Part),
    /// The open menu. Its rows are `Part::Choice`.
    Menu,
    /// A row of the list.
    File(usize),
}

impl Id {
    /// Tells the elements apart, for as long as the window lives.
    fn number(self) -> i32 {
        match self {
            Id::Playing => 50,
            Id::Keys => 51,
            Id::Menu => 52,
            Id::Part(part) => query::number(part) as i32,
            Id::File(index) => 10_000 + index as i32,
        }
    }
}

/// What a program told an element to do.
#[derive(Clone, Copy)]
enum Act {
    /// With the stamp of the element, because the window can change before it gets to it.
    Press(Id, u32),
    Focus(Id, u32),
    /// With the number of the session.
    Value(Part, f64, u64),
}

/// What programs were last told.
#[derive(Clone, Debug, Default, PartialEq)]
struct Told {
    /// With its stamp.
    focus: Option<(Id, u32)>,
    /// What the element that has the focus says of itself.
    name: String,
    value: String,
    number: f64,
    playing: String,
    /// What is wrong with it.
    message: String,
    /// The list is open.
    list: bool,
    /// The file that plays, by its place and its stamp.
    current: (usize, u32),
    time_left: bool,
    /// Changes with the elements that are there.
    shape: Vec<i32>,
}

#[derive(Default)]
pub struct Access {
    /// A program asked for the elements. COM stays on the thread of the window from then on.
    com: RefCell<Option<Com>>,
    active: Cell<bool>,
    told: RefCell<Told>,
    acts: RefCell<Vec<Act>>,
}

fn gone() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

/// For what an element does not have: a null pointer without an error.
fn nothing<T>() -> Result<T> {
    Err(Error::empty())
}

/// Looks at the window of an element, unless it is gone.
fn at<T>(window: Window, look: impl FnOnce(&App) -> Result<T>) -> Result<T> {
    let window = window.handle();
    // SAFETY: the pointer is null or the App that `run` set, which lives until after the message loop.
    // It is only used on the thread of the window, which is the one that changes and drops it.
    let app = unsafe {
        if GetWindowThreadProcessId(window, None) != GetCurrentThreadId() {
            return Err(gone());
        }

        (GetWindowLongPtrW(window, GWLP_USERDATA) as *const App).as_ref()
    };

    let app = app.ok_or_else(gone)?;

    if app.is_changing() {
        return Err(Error::from_hresult(HRESULT(UIA_E_TIMEOUT as i32)));
    }

    look(app)
}

impl App {
    /// Something of the window is borrowed for writing right now, further up in this very thread.
    fn is_changing(&self) -> bool {
        self.ui.try_borrow().is_err()
            || self.playlist.try_borrow().is_err()
            || self.session.try_borrow().is_err()
            || self.memory.try_borrow().is_err()
            || self.recent.try_borrow_mut().is_err()
    }

    fn element(&self, id: Id) -> Element {
        Element(Window::of(self), id, self.stamp(id))
    }

    /// Tells what an element stands for from what stands in the same place later: another file in the
    /// list, or another row of a menu. An element whose stamp has changed is gone.
    fn stamp(&self, id: Id) -> u32 {
        let mut hasher = DefaultHasher::new();

        match id {
            Id::File(index) => self.playlist.borrow().files.get(index).hash(&mut hasher),
            Id::Menu => self.ui.borrow().in_tracks().hash(&mut hasher),
            Id::Part(Part::Choice(index)) => {
                self.stamp(Id::Menu).hash(&mut hasher);
                self.sessions.get().hash(&mut hasher);
                self.name(id).hash(&mut hasher);
                format!("{:?}", self.ui.borrow().action(index)).hash(&mut hasher);
            }
            Id::Part(Part::Recent(index)) => {
                let memory = self.memory.borrow();

                memory
                    .files
                    .get(index)
                    .map(|entry| &entry.path)
                    .hash(&mut hasher);
            }
            Id::Part(Part::Update) => {
                let button = self.update.get().button();

                button.filter(|(_, usable)| *usable).hash(&mut hasher);
            }
            _ => {}
        }

        hasher.finish() as u32
    }

    /// Answers a program that asks what is in the window.
    pub(super) fn access(&self, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        // A 32 bit number, whatever the upper half says.
        if lparam.0 as i32 != UiaRootObjectId {
            return None;
        }

        if !self.access.active.replace(true) {
            *self.access.com.borrow_mut() = Com::apartment();

            if !self.is_changing() {
                *self.access.told.borrow_mut() = self.to_tell();
            }
        }

        let root: IRawElementProviderSimple = Root(Window::of(self)).into();

        // SAFETY: the parameters are those of the message.
        Some(unsafe { UiaReturnRawElementProvider(self.window, wparam, lparam, &root) })
    }

    /// The window goes away, and its elements with it.
    pub(super) fn end_access(&self) {
        if self.access.active.replace(false) {
            // SAFETY: this is how Windows is told, with no parameters.
            unsafe {
                UiaReturnRawElementProvider(self.window, WPARAM(0), LPARAM(0), None);
            }
        }
    }

    /// Does what programs told the elements.
    pub(super) fn act(&self) {
        for act in self.access.acts.take() {
            // The one before can have changed what is there.
            let same =
                |id, stamp| self.is_there(id) && self.stamp(id) == stamp && self.is_usable(id);

            match act {
                Act::Press(id, stamp) if same(id, stamp) => match id {
                    Id::File(index) => self.start(index),
                    Id::Part(part) => self.activate(part),
                    Id::Playing | Id::Keys | Id::Menu => {}
                },
                Act::Focus(id, stamp) if same(id, stamp) => self.focus_on(id),
                Act::Value(Part::Volume, volume, _) => {
                    self.set_volume((volume / 100.0) as f32, false);
                }
                Act::Value(_, seconds, session) if session == self.sessions.get() => {
                    self.with_session(|session| session.seek_to(seconds));
                }
                _ => {}
            }
        }

        self.refresh();
    }

    /// Windows has given the window the focus before.
    fn focus_on(&self, id: Id) {
        let layout = self.layout();
        // As with Tab, the list has it in the row that plays.
        let id = match id {
            Id::Part(Part::List) => Id::File(self.playlist.borrow().current),
            _ => id,
        };
        let mut ui = self.ui.borrow_mut();

        match (id, ui.menu) {
            (Id::Part(Part::Choice(index)), Some((kind, _))) => {
                ui.highlight(kind, index);

                if kind == MenuKind::Tracks {
                    ui.reveal_highlight(&layout);
                }
            }
            (Id::Part(part), _) if layout.part(part).is_some() => {
                ui.menu = None;
                ui.focus = Some(part);
            }
            (Id::File(index), _) if layout.list.is_some() => {
                ui.menu = None;
                ui.focus = Some(Part::List);
                ui.list_focus = Some(index);
                drop(ui);
                self.reveal(index);
            }
            _ => {}
        }
    }

    fn can_focus(&self, id: Id) -> bool {
        match id {
            Id::Playing | Id::Keys | Id::Menu => false,
            Id::Part(Part::Minimize | Part::Maximize | Part::Close) => false,
            _ => self.is_usable(id),
        }
    }

    fn has_focus(&self) -> Option<Id> {
        let ui = self.ui.borrow();

        match (ui.menu, ui.focus, ui.list_focus) {
            (Some((_, index)), ..) => Some(Id::Part(Part::Choice(index))),
            (None, Some(Part::List), Some(row)) => Some(Id::File(row)),
            (None, focus, _) => focus.map(Id::Part),
        }
    }

    /// The elements of the window, in the order that Tab goes through them.
    fn elements(&self) -> Vec<Id> {
        let layout = self.layout();
        let (menu, keys) = {
            let ui = self.ui.borrow();

            (ui.menu, ui.keys)
        };
        let mut elements = Vec::new();
        elements.extend(keys.then_some(Id::Keys));
        elements.extend(self.session.borrow().as_ref().map(|_| Id::Playing));
        elements.extend(tab_order(&layout).map(Id::Part));
        elements.extend(menu.map(|_| Id::Menu));
        // They are the last that Tab would come to.
        elements.extend(
            [Part::Minimize, Part::Maximize, Part::Close]
                .into_iter()
                .filter(|part| layout.part(*part).is_some())
                .map(Id::Part),
        );

        elements
    }

    /// How many elements are inside of this one.
    fn count_within(&self, id: Id) -> usize {
        match id {
            Id::Part(Part::List) => self.playlist.borrow().files.len(),
            Id::Menu => {
                let ui = self.ui.borrow();

                match ui.menu {
                    Some((MenuKind::Speed, _)) => SPEEDS.len(),
                    Some((MenuKind::Tracks, _)) => ui.rows.len(),
                    None => 0,
                }
            }
            _ => 0,
        }
    }

    /// The element beside this one, `step` away.
    fn beside(&self, id: Id, step: isize) -> Option<Id> {
        let within = |holder, index: usize, make: fn(usize) -> Id| {
            index
                .checked_add_signed(step)
                .filter(|index| *index < self.count_within(holder))
                .map(make)
        };

        match id {
            Id::File(index) => within(Id::Part(Part::List), index, Id::File),
            Id::Part(Part::Choice(index)) => {
                within(Id::Menu, index, |index| Id::Part(Part::Choice(index)))
            }
            _ => {
                let elements = self.elements();
                let index = elements.iter().position(|one| *one == id)?;

                elements.get(index.checked_add_signed(step)?).copied()
            }
        }
    }

    fn is_there(&self, id: Id) -> bool {
        match id {
            Id::File(index) => {
                self.layout().list.is_some() && index < self.count_within(Id::Part(Part::List))
            }
            Id::Part(Part::Choice(index)) => index < self.count_within(Id::Menu),
            _ => self.elements().contains(&id),
        }
    }

    /// Where an element is, in client DIP. None when it is scrolled out of view.
    fn place(&self, id: Id) -> Option<Rect> {
        let layout = self.layout();

        match id {
            Id::Playing | Id::Keys => Some(layout.stage),
            Id::Part(Part::Choice(index)) => {
                let (kind, _) = self.ui.borrow().menu?;

                self.choice_rectangle(&layout, kind, index)
            }
            Id::Part(part) => layout.part(part),
            Id::Menu => {
                let ui = self.ui.borrow();

                match ui.menu?.0 {
                    MenuKind::Speed => layout.speed_menu(),
                    MenuKind::Tracks => layout.tracks_menu(&ui.rows),
                }
            }
            Id::File(index) => {
                let list = layout.list?;
                let row = layout::row(list, index, self.ui.borrow().scroll);
                let rows = layout::rows(list);

                (row.bottom > rows.top && row.top < rows.bottom).then_some(row)
            }
        }
    }

    /// What plays: the title and the artist of music, or the name of the file, and what is wrong.
    fn playing_text(&self) -> String {
        let name = self.playlist.borrow().title();

        self.with_session(|session| {
            let state = session.shared.state();
            let tags = &state.tags;
            let title = match tags.title.as_str() {
                "" => &name,
                title => title,
            };

            [
                title,
                &tags.artist,
                &tags.album,
                state.message.as_deref().unwrap_or_default(),
            ]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<&str>>()
            .join(", ")
        })
        .unwrap_or(name)
    }

    fn name(&self, id: Id) -> String {
        match id {
            Id::Playing => self.playing_text(),
            Id::Keys => paint::keys_text(),
            Id::Menu => match self.ui.borrow().menu {
                Some((MenuKind::Speed, _)) => "Speed".into(),
                _ => "Sound and subtitles".into(),
            },
            Id::File(index) => {
                let playlist = self.playlist.borrow();

                playlist
                    .files
                    .get(index)
                    .map(|path| playlist::name(path))
                    .unwrap_or_default()
            }
            Id::Part(Part::Choice(index)) => {
                let ui = self.ui.borrow();

                match (ui.menu, ui.rows.get(index)) {
                    (Some((MenuKind::Speed, _)), _) => SPEEDS
                        .get(index)
                        .map_or(String::new(), |speed| layout::speed_text(*speed)),
                    (_, Some(Row::Heading(text))) => (*text).into(),
                    (_, Some(Row::Item { text, .. })) => text.clone(),
                    _ => String::new(),
                }
            }
            Id::Part(Part::Recent(index)) => {
                let recent = self.recent();

                recent
                    .get(index)
                    .map_or(String::new(), |(name, time)| format!("{name}, {time}"))
            }
            Id::Part(Part::Speed) => format!("Speed {}", layout::speed_text(self.speed.get())),
            Id::Part(Part::Time) => format!("Time {}", self.time()),
            Id::Part(Part::Update) => {
                let button = self.update.get().button();

                button.map_or(String::new(), |(words, _)| words)
            }
            Id::Part(part) => self.words(part).0.into(),
        }
    }

    fn words(&self, part: Part) -> (&'static str, &'static str) {
        let on = match part {
            Part::Play => {
                let failed = self.with_session(|session| session.shared.state().failed);

                !self.is_stopped() && failed != Some(true)
            }
            Part::Mute => self.muted.get(),
            // It leaves the full screen too.
            Part::Maximize => self.maximized() || self.windowed.get().is_some(),
            Part::Time => self.ui.borrow().time_left,
            _ => self.windowed.get().is_some(),
        };

        layout::words(part, on)
    }

    fn time(&self) -> String {
        let situation = self.situation();
        let left = self.ui.borrow().time_left;
        let (position, rest) = layout::time_text(situation.position, situation.duration, left);

        format!("{position}{rest}")
    }

    /// What a bar stands at, as words.
    fn value(&self, id: Id) -> String {
        match id {
            Id::Part(Part::Seek) => {
                let situation = self.situation();
                let position = layout::clock_text(situation.position);

                let place = match situation.duration {
                    Some(duration) => format!("{position} of {}", layout::clock_text(duration)),
                    None => position,
                };
                let chapter = self.with_session(|session| {
                    let chapters = &session.shared.state().chapters;

                    chapters::at(chapters, situation.position)
                        .map(|chapter| chapters[chapter].name.clone())
                });

                match chapter.flatten() {
                    Some(chapter) => format!("{place}, {chapter}"),
                    None => place,
                }
            }
            Id::Part(Part::Volume) => layout::volume_text(self.volume.get(), self.muted.get()),
            _ => String::new(),
        }
    }

    /// What a bar stands at: seconds of the file, or percent of the volume. Without a length there is no
    /// range that the seconds could be in.
    fn number(&self, id: Id) -> f64 {
        match id {
            Id::Part(Part::Volume) if self.muted.get() => 0.0,
            Id::Part(Part::Volume) => f64::from((self.volume.get() * 100.0).round()),
            Id::Part(Part::Seek) => {
                let situation = self.situation();

                situation.duration.map_or(0.0, |_| situation.position)
            }
            _ => 0.0,
        }
    }

    /// One of several of which one is on, and not something that only does something.
    fn is_choice(&self, id: Id) -> bool {
        match id {
            Id::File(_) => true,
            Id::Part(Part::Choice(index)) => {
                let ui = self.ui.borrow();

                !ui.in_tracks()
                    || matches!(
                        ui.action(index),
                        Some(Action::Sound(_) | Action::Subtitle(_))
                    )
            }
            _ => false,
        }
    }

    fn is_selected(&self, id: Id) -> bool {
        match id {
            Id::File(index) => self.playlist.borrow().current == index,
            Id::Part(Part::Choice(index)) => {
                let ui = self.ui.borrow();

                match ui.menu {
                    Some((MenuKind::Speed, _)) => SPEEDS.get(index) == Some(&self.speed.get()),
                    _ => matches!(ui.rows.get(index), Some(Row::Item { on: true, .. })),
                }
            }
            _ => false,
        }
    }

    fn is_usable(&self, id: Id) -> bool {
        match id {
            Id::Part(Part::Choice(index)) => {
                let ui = self.ui.borrow();

                !ui.in_tracks() || ui.rows.get(index).is_some_and(layout::is_choice)
            }
            Id::Part(Part::Update) => self.update.get().button().is_some_and(|(_, usable)| usable),
            Id::Part(part) => layout::usable(part, &self.situation()),
            _ => true,
        }
    }

    fn to_tell(&self) -> Told {
        let focus = self.has_focus();
        let mut shape: Vec<i32> = self.elements().into_iter().map(Id::number).collect();
        let within = self.count_within(Id::Menu);
        shape.extend((0..within).map(|index| self.stamp(Id::Part(Part::Choice(index))) as i32));
        let (current, files) = {
            let playlist = self.playlist.borrow();

            (playlist.current, playlist.files.clone())
        };
        // Another list is another allocation.
        shape.extend([files.len() as i32, Arc::as_ptr(&files) as usize as i32]);
        let (list, time_left) = {
            let ui = self.ui.borrow();

            (ui.list, ui.time_left)
        };
        let message = self.with_session(|session| session.shared.state().message.clone());

        Told {
            focus: focus.map(|id| (id, self.stamp(id))),
            number: focus.map_or(0.0, |id| self.number(id)),
            playing: self.playing_text(),
            message: message.flatten().unwrap_or_default(),
            list,
            current: (current, self.stamp(Id::File(current))),
            time_left,
            name: focus.map_or(String::new(), |id| self.name(id)),
            value: focus.map_or(String::new(), |id| self.value(id)),
            shape,
        }
    }

    /// Tells programs what changed, once one has asked for the elements.
    pub(super) fn tell(&self) {
        if !self.access.active.get() {
            return;
        }

        let now = self.to_tell();
        let before = self.access.told.replace(now.clone());

        if before == now {
            return;
        }

        let root: IRawElementProviderSimple = Root(Window::of(self)).into();
        // All of these fail when nobody listens any more, which is no failure of the player.
        let changed = |id, property, before: VARIANT, now: VARIANT| {
            let element: IRawElementProviderSimple = self.element(id).into();
            // SAFETY: the element is of this window.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(&element, property, &before, &now).ok();
            }
        };
        let raise = |element: IRawElementProviderSimple, event| {
            // SAFETY: the element is of this window.
            unsafe { UiaRaiseAutomationEvent(&element, event).ok() };
        };

        if before.shape != now.shape {
            // SAFETY: the change is of the window as a whole, so there is no number to give.
            unsafe {
                UiaRaiseStructureChangedEvent(
                    &root,
                    StructureChangeType_ChildrenInvalidated,
                    std::ptr::null_mut(),
                    0,
                )
                .ok();
            }
        }

        if before.playing != now.playing && !now.playing.is_empty() {
            let (before, now) = (before.playing.as_str(), now.playing.as_str());
            changed(Id::Playing, UIA_NamePropertyId, before.into(), now.into());
        }

        if before.message != now.message && !now.message.is_empty() {
            self.announce(&now.message);
        }

        if before.list != now.list {
            let state = |open| match open {
                true => VARIANT::from(ToggleState_On.0),
                false => VARIANT::from(ToggleState_Off.0),
            };
            let files = Id::Part(Part::Files);
            changed(
                files,
                UIA_ToggleToggleStatePropertyId,
                state(before.list),
                state(now.list),
            );
        }

        if before.current != now.current && self.is_there(Id::File(now.current.0)) {
            let file = self.element(Id::File(now.current.0));
            raise(file.into(), UIA_SelectionItem_ElementSelectedEventId);
        }

        if before.focus != now.focus {
            let element = match now.focus {
                Some((id, _)) => self.element(id).into(),
                None => root,
            };
            raise(element, UIA_AutomationFocusChangedEventId);
            return;
        }

        let Some((focus, _)) = now.focus else {
            return;
        };
        // The time goes on by itself, which is not worth a word each second.
        let ticks = focus == Id::Part(Part::Time) && before.time_left == now.time_left;

        if before.name != now.name && !ticks {
            let (before, now) = (before.name.as_str(), now.name.as_str());
            changed(focus, UIA_NamePropertyId, before.into(), now.into());
        }

        if before.value != now.value {
            let (words, new_words) = (before.value.as_str(), now.value.as_str());
            changed(
                focus,
                UIA_ValueValuePropertyId,
                words.into(),
                new_words.into(),
            );
            let (number, new_number) = (before.number.into(), now.number.into());
            changed(focus, UIA_RangeValueValuePropertyId, number, new_number);
        }
    }

    /// Has a screen reader say something that is only shown for a moment.
    pub(super) fn announce(&self, text: &str) {
        if !self.access.active.get() {
            return;
        }

        let root: IRawElementProviderSimple = Root(Window::of(self)).into();
        // SAFETY: the element is that of this window.
        unsafe {
            UiaRaiseNotificationEvent(
                &root,
                NotificationKind_ActionCompleted,
                NotificationProcessing_ImportantMostRecent,
                &BSTR::from(text),
                &BSTR::from("label"),
            )
            .ok();
        }
    }

    fn ask(&self, act: Act) -> Result<()> {
        self.access.acts.borrow_mut().push(act);

        // SAFETY: the window is live.
        unsafe { PostMessageW(Some(self.window), ACCESS, WPARAM(0), LPARAM(0)) }
    }
}

/// The number of the window, which any thread may hold.
#[derive(Clone, Copy)]
struct Window(isize);

impl Window {
    fn of(app: &App) -> Window {
        Window(app.window.0 as isize)
    }

    fn handle(self) -> HWND {
        HWND(self.0 as *mut _)
    }
}

/// The window itself. Windows adds what every window has, such as its name.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    Agile = false
)]
struct Root(Window);

fn options() -> ProviderOptions {
    ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        nothing()
    }

    fn GetPropertyValue(&self, _: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: fails for a window that is gone.
        unsafe { UiaHostProviderFromHwnd(self.0.handle()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let element = at(self.0, |app| {
            let elements = app.elements();
            let id = match direction {
                NavigateDirection_FirstChild => elements.first(),
                NavigateDirection_LastChild => elements.last(),
                // Windows knows what is around the window.
                _ => None,
            };

            Ok(id.map(|id| app.element(*id)))
        })?;

        element.map_or_else(nothing, |element| Ok(element.into()))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // Windows gives the window its own.
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.0).into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let mut point = POINT {
            x: x as i32,
            y: y as i32,
        };
        // SAFETY: `point` is writable.
        let _ = unsafe { ScreenToClient(self.0.handle(), &mut point) };

        let element = at(self.0, |app| {
            let layout = app.layout();
            let scale = 96.0 / app.dpi();
            let (x, y) = (point.x as f32 * scale, point.y as f32 * scale);
            let ui = app.ui.borrow();

            // From the top down, as they are drawn. The sheet of the keys takes every click.
            if ui.keys {
                return Ok(Some(app.element(Id::Keys)));
            }

            if let Some((true, index)) = ui.choice(&layout, x, y) {
                let id = index.map_or(Id::Menu, |index| Id::Part(Part::Choice(index)));

                return Ok(Some(app.element(id)));
            }

            let row = layout
                .list
                .filter(|list| list.contains(x, y))
                .and_then(|list| {
                    let count = app.playlist.borrow().files.len();

                    layout::row_at(list, y, ui.scroll, count)
                });

            let playing = || {
                let there = app.is_there(Id::Playing) && layout.stage.contains(x, y);

                there.then_some(Id::Playing)
            };
            let id = row
                .map(Id::File)
                .or_else(|| layout.at(x, y).map(Id::Part))
                .or_else(playing);

            Ok(id.map(|id| app.element(id)))
        })?;

        element.map_or_else(nothing, |element| Ok(element.into()))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let focus = at(self.0, |app| Ok(app.has_focus().map(|id| app.element(id))))?;

        focus.map_or_else(nothing, |element| Ok(element.into()))
    }
}

/// Something in the window, with its stamp.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IValueProvider,
    IRangeValueProvider,
    ISelectionProvider,
    ISelectionItemProvider,
    Agile = false
)]
struct Element(Window, Id, u32);

impl Element {
    /// Looks at the window, unless the element is not in it any more.
    fn at<T>(&self, look: impl FnOnce(&App) -> Result<T>) -> Result<T> {
        at(self.0, |app| {
            if app.is_there(self.1) && app.stamp(self.1) == self.2 {
                look(app)
            } else {
                Err(gone())
            }
        })
    }

    fn act(&self, act: Act) -> Result<()> {
        self.at(|app| {
            if !app.is_usable(self.1) {
                return Err(Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32)));
            }

            app.ask(act)
        })
    }

    fn kind(&self, app: &App) -> UIA_CONTROLTYPE_ID {
        match self.1 {
            Id::Playing | Id::Keys => UIA_TextControlTypeId,
            Id::Menu => UIA_MenuControlTypeId,
            Id::File(_) => UIA_ListItemControlTypeId,
            Id::Part(Part::List) => UIA_ListControlTypeId,
            Id::Part(Part::Seek | Part::Volume) => UIA_SliderControlTypeId,
            Id::Part(Part::Choice(index)) => match app.ui.borrow().rows.get(index) {
                Some(Row::Heading(_)) => UIA_TextControlTypeId,
                Some(Row::Separator) => UIA_SeparatorControlTypeId,
                _ => UIA_MenuItemControlTypeId,
            },
            Id::Part(_) => UIA_ButtonControlTypeId,
        }
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let (kind, choice) = self.at(|app| Ok((self.kind(app), app.is_choice(self.1))))?;
        let item = kind == UIA_ListItemControlTypeId || kind == UIA_MenuItemControlTypeId;
        let bar = kind == UIA_SliderControlTypeId;
        let files = self.1 == Id::Part(Part::Files);
        let has = match pattern {
            UIA_InvokePatternId => item || kind == UIA_ButtonControlTypeId && !files,
            UIA_TogglePatternId => files,
            UIA_ValuePatternId | UIA_RangeValuePatternId => bar,
            UIA_SelectionPatternId => matches!(self.1, Id::Menu | Id::Part(Part::List)),
            UIA_SelectionItemPatternId => choice,
            _ => false,
        };

        if has {
            self.to_interface::<IRawElementProviderSimple>().cast()
        } else {
            nothing()
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let id = self.1;

        self.at(|app| {
            Ok(match property {
                UIA_ControlTypePropertyId => VARIANT::from(self.kind(app).0),
                UIA_NamePropertyId => VARIANT::from(app.name(id).as_str()),
                UIA_AcceleratorKeyPropertyId => match id {
                    Id::Part(part) => VARIANT::from(app.words(part).1),
                    _ => VARIANT::default(),
                },
                UIA_IsEnabledPropertyId => VARIANT::from(app.is_usable(id)),
                UIA_IsKeyboardFocusablePropertyId => VARIANT::from(app.can_focus(id)),
                UIA_HasKeyboardFocusPropertyId => {
                    // SAFETY: a plain query.
                    let front = unsafe { GetForegroundWindow() } == app.window;

                    VARIANT::from(front && app.has_focus() == Some(id))
                }
                UIA_IsOffscreenPropertyId => VARIANT::from(app.place(id).is_none()),
                _ => VARIANT::default(),
            })
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        nothing()
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let id = self.1;
        let holder = match id {
            Id::File(_) => Some(Id::Part(Part::List)),
            Id::Part(Part::Choice(_)) => Some(Id::Menu),
            _ => None,
        };

        if direction == NavigateDirection_Parent {
            return match holder {
                Some(holder) => self.at(|app| Ok(app.element(holder).into())),
                None => Ok(Root(self.0).into()),
            };
        }

        let to = self.at(|app| {
            let within = |index| match id {
                Id::Menu => Id::Part(Part::Choice(index)),
                _ => Id::File(index),
            };
            let last = app.count_within(id).checked_sub(1);

            let to = match direction {
                NavigateDirection_NextSibling => app.beside(id, 1),
                NavigateDirection_PreviousSibling => app.beside(id, -1),
                NavigateDirection_FirstChild => last.map(|_| within(0)),
                NavigateDirection_LastChild => last.map(within),
                _ => None,
            };

            Ok(to.map(|id| app.element(id)))
        })?;

        to.map_or_else(nothing, |element| Ok(element.into()))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let numbers = [UiaAppendRuntimeId as i32, self.1.number(), self.2 as i32];

        // SAFETY: the array has room for the numbers, and belongs to who asked.
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, numbers.len() as u32);

            for (index, number) in numbers.iter().enumerate() {
                SafeArrayPutElement(array, &(index as i32), (&raw const *number).cast())?;
            }

            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        self.at(|app| {
            let Some(rect) = app.place(self.1) else {
                return Ok(UiaRect::default());
            };
            let scale = f64::from(app.dpi() / 96.0);
            let mut corner = POINT::default();
            // SAFETY: `corner` is writable.
            let _ = unsafe { ClientToScreen(app.window, &mut corner) };

            Ok(UiaRect {
                left: f64::from(corner.x) + f64::from(rect.left) * scale,
                top: f64::from(corner.y) + f64::from(rect.top) * scale,
                width: f64::from(rect.width()) * scale,
                height: f64::from(rect.height()) * scale,
            })
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        if !self.at(|app| Ok(app.can_focus(self.1)))? {
            return Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)));
        }

        self.act(Act::Focus(self.1, self.2))
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.0).into())
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        self.act(Act::Press(self.1, self.2))
    }
}

/// The button of the list, which stays pressed while the list is there.
impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        self.act(Act::Press(self.1, self.2))
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        self.at(|app| {
            Ok(match app.ui.borrow().list {
                true => ToggleState_On,
                false => ToggleState_Off,
            })
        })
    }
}

/// The bars, as words.
impl IValueProvider_Impl for Element_Impl {
    fn SetValue(&self, _: &PCWSTR) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn Value(&self) -> Result<BSTR> {
        self.at(|app| Ok(BSTR::from(app.value(self.1))))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        // As words. A number is taken below.
        Ok(true.into())
    }
}

/// The bars, as a number: seconds of the file, or percent of the volume.
impl IRangeValueProvider_Impl for Element_Impl {
    fn SetValue(&self, value: f64) -> Result<()> {
        let Id::Part(part) = self.1 else {
            return Err(gone());
        };

        if !(0.0..=self.Maximum()?).contains(&value) {
            return Err(Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }

        let session = self.at(|app| Ok(app.sessions.get()))?;

        self.act(Act::Value(part, value, session))
    }

    fn Value(&self) -> Result<f64> {
        self.at(|app| Ok(app.number(self.1)))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        self.at(|app| Ok((!app.is_usable(self.1)).into()))
    }

    fn Maximum(&self) -> Result<f64> {
        self.at(|app| {
            Ok(match self.1 {
                Id::Part(Part::Volume) => 100.0,
                _ => app.situation().duration.unwrap_or(0.0),
            })
        })
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(0.0)
    }

    fn LargeChange(&self) -> Result<f64> {
        self.SmallChange()
    }

    fn SmallChange(&self) -> Result<f64> {
        Ok(match self.1 {
            Id::Part(Part::Volume) => f64::from(VOLUME_STEP) * 100.0,
            _ => SEEK_STEP,
        })
    }
}

/// The list and the open menu.
impl ISelectionProvider_Impl for Element_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let selected: Vec<IRawElementProviderSimple> = self.at(|app| {
            let within = |index| match self.1 {
                Id::Menu => Id::Part(Part::Choice(index)),
                _ => Id::File(index),
            };
            let on = (0..app.count_within(self.1))
                .map(within)
                .filter(|id| app.is_selected(*id));

            Ok(on.map(|id| app.element(id).into()).collect())
        })?;

        // SAFETY: the array has room for the elements, takes a reference to each, and belongs to who
        // asked.
        unsafe {
            let array = SafeArrayCreateVector(VT_UNKNOWN, 0, selected.len() as u32);

            for (index, element) in selected.iter().enumerate() {
                SafeArrayPutElement(array, &(index as i32), element.as_raw())?;
            }

            Ok(array)
        }
    }

    fn CanSelectMultiple(&self) -> Result<BOOL> {
        // The menu has one for the sound and one for the subtitles.
        self.at(|app| Ok((self.1 == Id::Menu && app.ui.borrow().in_tracks()).into()))
    }

    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok(false.into())
    }
}

/// The rows of the list and of the menus. The selected one plays, or is on.
impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        // What plays would start again.
        if self.IsSelected()?.as_bool() {
            return Ok(());
        }

        self.act(Act::Press(self.1, self.2))
    }

    fn AddToSelection(&self) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        self.AddToSelection()
    }

    fn IsSelected(&self) -> Result<BOOL> {
        self.at(|app| Ok(app.is_selected(self.1).into()))
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let holder = match self.1 {
            Id::File(_) => Id::Part(Part::List),
            _ => Id::Menu,
        };

        self.at(|app| Ok(app.element(holder).into()))
    }
}
