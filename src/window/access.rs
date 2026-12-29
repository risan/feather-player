//! What a screen reader sees of the window, through UI Automation. The window draws itself, so Windows
//! cannot tell what is in it. All of this, and the library of Windows for it, waits until a program
//! asks.
//!
//! An element holds no state: it looks at the window each time it is asked. Windows asks on the thread
//! of the window, because the elements are bound to it, and may do so while the window waits for
//! another program. So nothing of the window is borrowed for writing when it talks to Windows here. What
//! an element is told to do waits in a queue until the window gets its next message.

// The names that Windows has for them.
#![allow(non_upper_case_globals)]

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GWLP_USERDATA, GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, PostMessageW,
};
use windows::core::{BOOL, BSTR, Error, HRESULT, IUnknown, Interface, PCWSTR, Result, implement};
use windows_core::IUnknownImpl;

use super::{ACCESS, App, query};
use crate::input::{SEEK_STEP, VOLUME_STEP, tab_order};
use crate::layout::{self, MenuKind, Part, Rect, Row, SPEEDS};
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
    Press(Id),
    Focus(Id),
    Value(Part, f64),
}

/// What programs were last told.
#[derive(Clone, Debug, Default, PartialEq)]
struct Told {
    focus: Option<Id>,
    /// What the element that has the focus says of itself.
    name: String,
    value: String,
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

    look(app.ok_or_else(gone)?)
}

impl App {
    /// Answers a program that asks what is in the window.
    pub(super) fn access(&self, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        // A 32 bit number, whatever the upper half says.
        if lparam.0 as i32 != UiaRootObjectId {
            return None;
        }

        if !self.access.active.replace(true) {
            *self.access.com.borrow_mut() = Com::apartment();
            *self.access.told.borrow_mut() = self.to_tell();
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
            match act {
                Act::Press(Id::File(index)) => self.start(index),
                Act::Press(Id::Part(part)) => self.activate(part),
                Act::Value(Part::Volume, volume) => {
                    self.set_volume((volume / 100.0) as f32, false);
                }
                Act::Value(_, seconds) => {
                    self.with_session(|session| session.seek_to(seconds));
                }
                Act::Focus(id) => self.focus_on(id),
                Act::Press(_) => {}
            }
        }

        self.refresh();
    }

    /// Windows has given the window the focus before.
    fn focus_on(&self, id: Id) {
        let layout = self.layout();
        let mut ui = self.ui.borrow_mut();

        match (id, ui.menu) {
            (Id::Part(Part::Choice(index)), Some((kind, _))) => ui.highlight(kind, index),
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
        let name = self
            .playlist
            .borrow()
            .current()
            .map(playlist::name)
            .unwrap_or_default();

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
            Part::Play => !self.is_stopped(),
            Part::Mute => self.muted.get(),
            Part::Maximize => self.maximized(),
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

                match situation.duration {
                    Some(duration) => format!("{position} of {}", layout::clock_text(duration)),
                    None => position,
                }
            }
            Id::Part(Part::Volume) => layout::volume_text(self.volume.get(), self.muted.get()),
            _ => String::new(),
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
        shape.push(self.count_within(Id::Part(Part::List)) as i32);
        shape.push(self.count_within(Id::Menu) as i32);

        Told {
            focus,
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
        let changed = |id, property, before: &str, now: &str| {
            let element: IRawElementProviderSimple = Element(Window::of(self), id).into();
            // SAFETY: the element is of this window.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    &element,
                    property,
                    &VARIANT::from(before),
                    &VARIANT::from(now),
                )
                .ok();
            }
        };

        // Fails when nobody listens any more, which is no failure of the player.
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

        let Some(focus) = now.focus else {
            return;
        };

        if before.focus != now.focus {
            let element: IRawElementProviderSimple = Element(Window::of(self), focus).into();
            // SAFETY: the element is of this window.
            unsafe {
                UiaRaiseAutomationEvent(&element, UIA_AutomationFocusChangedEventId).ok();
            }
            return;
        }

        if before.name != now.name && focus != Id::Part(Part::Time) {
            changed(focus, UIA_NamePropertyId, &before.name, &now.name);
        }

        if before.value != now.value {
            changed(focus, UIA_ValueValuePropertyId, &before.value, &now.value);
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
        let elements = at(self.0, |app| Ok(app.elements()))?;
        let id = match direction {
            NavigateDirection_FirstChild => elements.first(),
            NavigateDirection_LastChild => elements.last(),
            // Windows knows what is around the window.
            _ => None,
        };

        id.map_or_else(nothing, |id| Ok(Element(self.0, *id).into()))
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

        let id = at(self.0, |app| {
            let layout = app.layout();
            let scale = 96.0 / app.dpi();
            let (x, y) = (point.x as f32 * scale, point.y as f32 * scale);
            let ui = app.ui.borrow();

            if let Some((true, index)) = ui.choice(&layout, x, y) {
                return Ok(Some(
                    index.map_or(Id::Menu, |index| Id::Part(Part::Choice(index))),
                ));
            }

            let row = layout
                .list
                .filter(|list| list.contains(x, y))
                .and_then(|list| {
                    let count = app.playlist.borrow().files.len();

                    layout::row_at(list, y, ui.scroll, count)
                });

            Ok(row.map(Id::File).or_else(|| layout.at(x, y).map(Id::Part)))
        })?;

        id.map_or_else(nothing, |id| Ok(Element(self.0, id).into()))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let focus = at(self.0, |app| Ok(app.has_focus()))?;

        focus.map_or_else(nothing, |id| Ok(Element(self.0, id).into()))
    }
}

/// Something in the window.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IValueProvider,
    IRangeValueProvider,
    ISelectionItemProvider,
    Agile = false
)]
struct Element(Window, Id);

impl Element {
    /// Looks at the window, unless the element is not in it any more.
    fn at<T>(&self, look: impl FnOnce(&App) -> Result<T>) -> Result<T> {
        at(self.0, |app| {
            if app.is_there(self.1) {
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
        let kind = self.at(|app| Ok(self.kind(app)))?;
        let item = kind == UIA_ListItemControlTypeId || kind == UIA_MenuItemControlTypeId;
        let bar = kind == UIA_SliderControlTypeId;
        let files = self.1 == Id::Part(Part::Files);
        let has = match pattern {
            UIA_InvokePatternId => item || kind == UIA_ButtonControlTypeId && !files,
            UIA_TogglePatternId => files,
            UIA_ValuePatternId | UIA_RangeValuePatternId => bar,
            UIA_SelectionItemPatternId => item,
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
                UIA_IsKeyboardFocusablePropertyId => VARIANT::from(match id {
                    Id::Playing | Id::Keys | Id::Menu => false,
                    Id::Part(Part::Minimize | Part::Maximize | Part::Close) => false,
                    _ => app.is_usable(id),
                }),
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
            return Ok(match holder {
                Some(holder) => Element(self.0, holder).into(),
                None => Root(self.0).into(),
            });
        }

        let to = self.at(|app| {
            let within = |index| match id {
                Id::Menu => Id::Part(Part::Choice(index)),
                _ => Id::File(index),
            };
            let last = app.count_within(id).checked_sub(1);

            Ok(match direction {
                NavigateDirection_NextSibling => app.beside(id, 1),
                NavigateDirection_PreviousSibling => app.beside(id, -1),
                NavigateDirection_FirstChild => last.map(|_| within(0)),
                NavigateDirection_LastChild => last.map(within),
                _ => None,
            })
        })?;

        to.map_or_else(nothing, |id| Ok(Element(self.0, id).into()))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let numbers = [UiaAppendRuntimeId as i32, self.1.number()];

        // SAFETY: the array has room for both numbers, and belongs to who asked.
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
        self.act(Act::Focus(self.1))
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.0).into())
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        self.act(Act::Press(self.1))
    }
}

/// The button of the list, which stays pressed while the list is there.
impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        self.act(Act::Press(self.1))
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

        self.act(Act::Value(part, value))
    }

    fn Value(&self) -> Result<f64> {
        self.at(|app| {
            Ok(match self.1 {
                Id::Part(Part::Volume) if app.muted.get() => 0.0,
                Id::Part(Part::Volume) => f64::from((app.volume.get() * 100.0).round()),
                _ => app.situation().position,
            })
        })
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

/// The rows of the list and of the menus. The selected one plays, or is on.
impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        self.act(Act::Press(self.1))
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

        Ok(Element(self.0, holder).into())
    }
}
