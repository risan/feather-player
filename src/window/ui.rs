//! What the mouse and the keyboard hold in the window, and how it is kept in line with what is
//! there.

use std::sync::Arc;

use super::update::State;
use crate::layout::{self, Action, Kind, Layout, MenuKind, Part, Row, SPEEDS, Situation};

/// The shortest time between two jumps while the seek bar is dragged, in milliseconds.
const DRAG: i64 = 100;

/// A drag of the seek bar. It jumps at most every `DRAG` milliseconds, and to the place where it is
/// let go.
#[derive(Clone, Copy, Debug, Default)]
pub struct Drag {
    pub fraction: f64,
    /// When the last jump was made, on the counter of `sys::now`.
    sought: Option<i64>,
    /// Where it went.
    issued: Option<f64>,
}

impl Drag {
    pub fn at(fraction: f64) -> Drag {
        Drag {
            fraction,
            ..Drag::default()
        }
    }

    /// The place to jump to now, or the milliseconds until the next jump may be made.
    pub fn due(&mut self, now: i64) -> Result<f64, u32> {
        // The counter counts in units of 100 ns.
        if let Some(sought) = self.sought {
            let left = DRAG - (now - sought) / 10_000;

            if left > 0 {
                return Err(left as u32);
            }
        }

        self.sought = Some(now);
        self.issued = Some(self.fraction);

        Ok(self.fraction)
    }

    /// Where to jump when the button is let go at `fraction`. None when the last jump went there.
    pub fn release(&self, fraction: f64) -> Option<f64> {
        (self.issued != Some(fraction)).then_some(fraction)
    }
}

/// What the mouse button is held down on.
#[derive(Clone, Copy, Debug)]
pub enum Grab {
    Seek(Drag),
    Volume,
    Button,
    /// The picture, where it was pressed, and whether letting go plays or pauses.
    Picture {
        x: f32,
        y: f32,
        click: bool,
    },
}

/// What the first click of a double click did to playback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FirstClick {
    Toggled,
    /// It started a finished file again, which was at this place.
    Replayed(f64),
}

#[derive(Default)]
pub struct Ui {
    pub list: bool,
    pub scroll: f32,
    pub list_hover: Option<usize>,
    pub list_focus: Option<usize>,
    pub hover: Option<Part>,
    /// The mouse is over the title bar.
    pub over_title: bool,
    pub pressed: Option<Part>,
    /// What the update button said when the mouse button went down.
    pub update_held: State,
    pub focus: Option<Part>,
    pub pointer: (f32, f32),
    pub grab: Option<Grab>,
    /// The mouse moved over the window less than 2 seconds ago.
    pub moved: bool,
    /// The right click menu is open.
    pub context: bool,
    /// The menu that is open, and its highlighted choice.
    pub menu: Option<(MenuKind, usize)>,
    /// What the highlighted row of the tracks menu does, and what the row does that the mouse went
    /// down on. Rows can come while the menu is open, so their numbers do not hold.
    pub menu_on: Option<Action>,
    pub menu_held: Option<Action>,
    pub menu_scroll: f32,
    /// What the keys do is shown, until any key or click.
    pub keys: bool,
    /// The key that closed it may still be held, and what it types is not a command.
    pub keys_closed: bool,
    /// The rows of the tracks menu as it was last drawn. None while it is closed.
    pub rows: Arc<Vec<Row>>,
    pub tooltip: Option<Part>,
    pub clicked: Option<FirstClick>,
    /// A label, and the control that says the same when it is there.
    pub label: Option<(String, Option<Part>)>,
    pub time_left: bool,
    /// The controls are wanted, as last told to the renderer.
    pub shown: bool,
    /// The playback that all of the above belongs to.
    session: u64,
    /// The list and its current file as they were last scrolled into view.
    revealed: (Option<layout::Rect>, usize),
}

impl Ui {
    /// Drops what belongs to another file, or to a control or a row that is not there any more, and
    /// scrolls the list to the current file when the file or the list's place changed.
    pub fn settle(&mut self, layout: &Layout, kind: Kind, situation: &Situation, session: u64) {
        if self.session != session {
            self.session = session;
            self.grab = None;
            self.pressed = None;
            self.tooltip = None;
            self.menu = None;
            self.clicked = None;
            self.label = None;
            self.list_focus = self.list_focus.map(|_| situation.current);
        }

        let count = situation.count;
        self.list_hover = self.list_hover.filter(|row| *row < count);
        self.list_focus = self
            .list_focus
            .filter(|_| self.focus == Some(Part::List) && count > 0)
            .map(|row| row.min(count - 1));

        // While a file opens its controls are not there yet, and what was held waits for them.
        if kind != Kind::Opening {
            let there = |part: &Part| layout.part(*part).is_some();
            // Previous and next keep the focus while dimmed: they are still where Tab left it.
            self.focus = self.focus.filter(|part| {
                there(part)
                    && (matches!(part, Part::Previous | Part::Next)
                        || layout::usable(*part, situation))
            });
            let open = |kind| match kind {
                MenuKind::Speed => there(&Part::Speed) && layout::usable(Part::Speed, situation),
                MenuKind::Tracks => there(&Part::Tracks),
            };
            self.menu = self.menu.filter(|(kind, _)| open(*kind));

            let menu_open = self.menu.is_some();
            let here = |part: &Part| there(part) || matches!(part, Part::Choice(_)) && menu_open;
            self.hover = self.hover.filter(here);
            self.pressed = self.pressed.filter(here);
            self.tooltip = self.tooltip.filter(here);

            let gone = match self.grab {
                Some(Grab::Seek(_)) => !there(&Part::Seek),
                Some(Grab::Volume) => !there(&Part::Volume),
                _ => false,
            };
            self.grab = self.grab.filter(|_| !gone);
        }

        if !self.in_tracks() && !self.rows.is_empty() {
            self.rows = Arc::default();
        }

        let Some(list) = layout.list else {
            self.revealed = (None, 0);
            return;
        };
        let place = (Some(list), situation.current);

        if self.revealed != place {
            self.revealed = place;
            self.scroll = layout::reveal(list, situation.current, self.scroll, count);
        }

        self.scroll = layout::clamp_scroll(list, self.scroll, count);
    }

    /// Whether the tracks menu is open.
    pub fn in_tracks(&self) -> bool {
        matches!(self.menu, Some((MenuKind::Tracks, _)))
    }

    /// What a row of the tracks menu does.
    pub fn action(&self, index: usize) -> Option<Action> {
        match self.rows.get(index) {
            Some(Row::Item { action, .. }) => Some(*action),
            _ => None,
        }
    }

    /// Opens the tracks menu on the last row that is on.
    pub fn open_tracks(&mut self, layout: &Layout, rows: Vec<Row>) {
        let on = |row: &Row| matches!(row, Row::Item { on: true, .. });
        let at = rows.iter().rposition(on).unwrap_or(0);
        let at = layout::next_choice(&rows, at, 0);
        self.rows = Arc::new(rows);
        self.menu_scroll = 0.0;
        self.highlight(MenuKind::Tracks, at);
        self.reveal_highlight(layout);
    }

    /// Puts the highlight of a menu, which is then open, on this choice.
    pub fn highlight(&mut self, kind: MenuKind, index: usize) {
        self.menu = Some((kind, index));
        self.menu_on = self.action(index);
    }

    /// Scrolls the tracks menu so that its highlight is seen.
    pub fn reveal_highlight(&mut self, layout: &Layout) {
        if let (Some((_, at)), Some(menu)) = (self.menu, layout.tracks_menu(&self.rows)) {
            self.menu_scroll = layout::reveal_row(menu, &self.rows, at, self.menu_scroll);
        }
    }

    /// Takes the rows of the open tracks menu as they are now. The highlight goes along with what it
    /// was on, and stays in view.
    pub fn take_rows(&mut self, layout: &Layout, rows: Vec<Row>) {
        let Some((MenuKind::Tracks, at)) = self.menu else {
            return;
        };
        let changed = self.rows.len() != rows.len();

        if *self.rows != rows {
            self.rows = Arc::new(rows);
        }

        let at = (0..self.rows.len())
            .find(|index| self.menu_on.is_some() && self.action(*index) == self.menu_on)
            .unwrap_or(at);
        self.highlight(MenuKind::Tracks, layout::next_choice(&self.rows, at, 0));

        if changed {
            // What the mouse held may be another row now.
            self.hover = self.hover.filter(|part| !matches!(part, Part::Choice(_)));
            self.pressed = self.pressed.filter(|part| !matches!(part, Part::Choice(_)));
            self.reveal_highlight(layout);
        }

        self.scroll_menu(layout, 0.0);
    }

    /// Scrolls the tracks menu on by `distance`, no further than its ends.
    pub fn scroll_menu(&mut self, layout: &Layout, distance: f32) {
        if let Some(menu) = layout.tracks_menu(&self.rows) {
            let scroll = self.menu_scroll + distance;
            self.menu_scroll = layout::clamp_menu_scroll(menu, &self.rows, scroll);
        }
    }

    /// Whether letting go on this row of the tracks menu chooses it: it does what the row did that
    /// the mouse went down on.
    pub fn released_on(&mut self, index: usize) -> bool {
        self.menu_held
            .take()
            .is_some_and(|held| self.action(index) == Some(held))
    }

    /// Whether a point is in the open menu, and the choice of it there. None without a menu.
    pub fn choice(&self, layout: &Layout, x: f32, y: f32) -> Option<(bool, Option<usize>)> {
        let (kind, _) = self.menu?;
        let (menu, index) = match kind {
            MenuKind::Speed => {
                let menu = layout.speed_menu()?;
                let at = |index: &usize| layout::menu_item(menu, *index).contains(x, y);

                (menu, (0..SPEEDS.len()).find(at))
            }
            MenuKind::Tracks => {
                let menu = layout.tracks_menu(&self.rows)?;
                let index = layout::tracks_item_at(menu, &self.rows, x, y, self.menu_scroll);

                (menu, index)
            }
        };

        Some((menu.contains(x, y), index))
    }

    /// Whether the controls are to be seen. They leave only a video that plays with nothing held.
    pub fn wants_controls(&self, video: bool, stopped: bool) -> bool {
        !video
            || stopped
            || self.moved
            || self.over_title
            || self.hover.is_some()
            || self.grab.is_some()
            || self.context
            || self.menu.is_some()
            || self.keys
            || self.focus.is_some()
    }

    /// Takes away a label whose control now shows the same.
    pub fn drop_label_that_shows(&mut self, layout: &Layout) {
        self.label
            .take_if(|(_, part)| part.is_some_and(|part| layout.part(part).is_some()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Shape, layout};

    fn window(kind: Kind, width: f32, height: f32, list: bool) -> Layout {
        layout(&Shape {
            width,
            height,
            kind,
            duration: Some(60.0),
            list,
            ..Shape::default()
        })
    }

    fn files(count: usize, current: usize) -> Situation {
        Situation {
            current,
            count,
            duration: Some(60.0),
            ..Situation::default()
        }
    }

    #[test]
    fn the_tracks_menu_holds_on_to_what_a_row_does_and_not_its_number() {
        let item = |action| Row::Item {
            text: String::new(),
            action,
            on: false,
            enabled: true,
        };
        let off = Action::Subtitle(None);
        let found = Action::Subtitle(Some(0));
        let layout = window(Kind::Video, 960.0, 500.0, false);
        let mut ui = Ui::default();
        ui.open_tracks(&layout, vec![item(off), item(Action::OpenSubtitle)]);
        ui.highlight(MenuKind::Tracks, 1);
        let held = ui.action(1);

        // A file beside the video is found while the menu is open.
        let after = vec![item(off), item(found), item(Action::OpenSubtitle)];
        ui.take_rows(&layout, after);

        assert_eq!(ui.menu, Some((MenuKind::Tracks, 2)));
        ui.menu_held = held;
        assert!(!ui.released_on(1));
        ui.menu_held = held;
        assert!(ui.released_on(2));
    }

    #[test]
    fn what_is_not_there_any_more_is_not_held() {
        let mut ui = Ui {
            focus: Some(Part::Open),
            ..Ui::default()
        };
        // The empty window gets a video.
        ui.settle(
            &window(Kind::Video, 960.0, 500.0, false),
            Kind::Video,
            &files(1, 0),
            1,
        );
        assert_eq!(ui.focus, None);

        // Ten rows, the eighth with the focus, then two files are dropped.
        ui.list = true;
        ui.focus = Some(Part::List);
        ui.list_focus = Some(8);
        ui.grab = Some(Grab::Seek(Drag::at(0.5)));
        let beside = window(Kind::Video, 960.0, 500.0, true);
        ui.settle(&beside, Kind::Video, &files(2, 0), 2);
        assert_eq!(ui.list_focus, Some(0));
        assert!(ui.grab.is_none(), "the drag was of another file");

        // A list that got shorter while the same file plays.
        ui.list_focus = Some(8);
        ui.settle(&beside, Kind::Video, &files(2, 0), 2);
        assert_eq!(ui.list_focus, Some(1));

        // The speed menu, and a window too narrow for its button.
        ui.menu = Some((MenuKind::Speed, 1));
        ui.hover = Some(Part::Choice(1));
        ui.settle(
            &window(Kind::Video, 360.0, 200.0, false),
            Kind::Video,
            &files(2, 0),
            2,
        );
        assert_eq!((ui.menu, ui.hover), (None, None));

        // A choice is not hovered once its menu is closed.
        ui.hover = Some(Part::Choice(2));
        ui.settle(&beside, Kind::Video, &files(2, 0), 2);
        assert_eq!(ui.hover, None);
    }

    #[test]
    fn a_mouse_that_rests_on_the_list_or_the_title_bar_keeps_the_controls() {
        let mut ui = Ui::default();
        assert!(!ui.wants_controls(true, false));

        ui.hover = Some(Part::List);
        assert!(ui.wants_controls(true, false));

        ui.hover = None;
        ui.over_title = true;
        assert!(ui.wants_controls(true, false));
    }

    #[test]
    fn a_label_goes_only_when_its_control_shows_the_same() {
        let narrow = window(Kind::Video, 360.0, 200.0, false);
        let mut ui = Ui {
            label: Some(("1.25\u{d7}".into(), Some(Part::Speed))),
            ..Ui::default()
        };

        ui.drop_label_that_shows(&narrow);
        assert!(ui.label.is_some());

        ui.drop_label_that_shows(&window(Kind::Video, 960.0, 500.0, false));
        assert!(ui.label.is_none());
    }

    #[test]
    fn the_current_file_is_in_view_once_the_list_has_its_place() {
        let mut ui = Ui::default();
        // As it opens, the list has more room than under the music that it turns out to be.
        ui.settle(
            &window(Kind::Opening, 576.0, 440.0, true),
            Kind::Opening,
            &files(20, 9),
            1,
        );
        let low = window(Kind::Music, 576.0, 440.0, true);
        ui.settle(&low, Kind::Music, &files(20, 9), 1);

        let row = layout::row(low.list.unwrap(), 9, ui.scroll);
        assert!(row.bottom <= 440.0, "{row:?}");

        // What the user scrolls to stays.
        ui.scroll = 0.0;
        ui.settle(&low, Kind::Music, &files(20, 9), 1);
        assert_eq!(ui.scroll, 0.0);
    }

    #[test]
    fn a_drag_jumps_at_most_every_tenth_of_a_second_and_to_where_it_is_let_go() {
        let millisecond = 10_000;
        let mut drag = Drag::at(0.1);
        assert_eq!(drag.due(0), Ok(0.1));

        drag.fraction = 0.2;
        assert_eq!(drag.due(20 * millisecond), Err(80));
        drag.fraction = 0.3;
        assert_eq!(drag.due(110 * millisecond), Ok(0.3));
        // What was waiting for the first jump must not come 10 ms after this one.
        assert_eq!(drag.due(120 * millisecond), Err(90));

        assert_eq!(drag.release(0.3), None);
        assert_eq!(drag.release(0.8), Some(0.8));
    }
}
