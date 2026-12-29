//! Where everything in the window is, in device independent pixels. The window asks it what is under
//! the mouse, and the renderer where to draw, so the two cannot differ.

use crate::playlist;

pub const TITLE_HEIGHT: f32 = 32.0;
pub const CAPTION_WIDTH: f32 = 44.0;
/// The update button in the title bar, with the space around it. It is as wide for every text, so that
/// it does not move while it is used.
pub const UPDATE_WIDTH: f32 = 124.0;
pub const MINIMUM: (f32, f32) = (360.0, 200.0);
/// The size of a fresh window, which also fits music.
pub const SMALL: (f32, f32) = (576.0, 220.0);
/// The part at the bottom with the seek bar and the buttons under it.
pub const BAR_HEIGHT: f32 = 62.0;
pub const COVER: f32 = 104.0;
pub const LIST_HEADER: f32 = 31.0;
pub const LIST_ROW: f32 = 27.0;
pub const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
const LIST_WIDTH: f32 = 250.0;
/// Narrower windows, and full screen, show the list over the picture.
const LIST_BESIDE_FROM: f32 = 700.0;
const ROW_HEIGHT: f32 = 42.0;
const BUTTON: (f32, f32) = (34.0, 32.0);
const VOLUME_WIDTH: f32 = 90.0;
/// The volume bar inside its part: how far from the left, and how long.
const VOLUME_BAR: (f32, f32) = (4.0, 76.0);
/// The seek track inside its part: how far from each side.
const SEEK_MARGIN: f32 = 14.0;
const GAP: f32 = 2.0;
const EDGE: f32 = 8.0;
const MENU: (f32, f32) = (96.0, 26.0);
/// The menu of sound and subtitle tracks: how wide, and how tall each kind of row is.
const TRACKS_WIDTH: f32 = 206.0;
const HEADING_HEIGHT: f32 = 23.0;
const ITEM_HEIGHT: f32 = 26.0;
const SEPARATOR_HEIGHT: f32 = 11.0;
/// The empty window with recent files: its margins, and the height of one of them.
const RECENT_MARGIN: f32 = 14.0;
pub const RECENT_ROW: f32 = 28.0;
const MENU_PADDING: f32 = 5.0;
/// The empty window: the Open button, the box of its key and the words after it, which are
/// centred together.
const OPEN: (f32, f32) = (90.0, 32.0);
pub const OPEN_GAP: f32 = 10.0;
const EMPTY_WIDTH: f32 = OPEN.0 + OPEN_GAP + 46.0 + OPEN_GAP + 96.0;
/// How far above the bottom of the stage a tooltip of a button ends, which is clear of the seek bar.
const TOOLTIP_LIFT: f32 = BAR_HEIGHT + 12.0;
pub const TOOLTIP_HEIGHT: f32 = 22.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn new(left: f32, top: f32, width: f32, height: f32) -> Rect {
        Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Something that the mouse or the keyboard can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Minimize,
    Maximize,
    Close,
    Seek,
    Play,
    Previous,
    Next,
    Mute,
    Volume,
    Time,
    Speed,
    Files,
    FullScreen,
    Open,
    /// The list of files, as a whole.
    List,
    /// The button of the menu of sound and subtitles.
    Tracks,
    /// The button in the title bar that gets and starts a new version.
    Update,
    /// A speed in the speed menu, or a row of the tracks menu.
    Choice(usize),
    /// A recent file of the empty window.
    Recent(usize),
}

/// Which menu is open above its button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Speed,
    Tracks,
}

/// What a row of the tracks menu does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Sound(usize),
    /// A subtitle track, or none.
    Subtitle(Option<usize>),
    OpenSubtitle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Heading(&'static str),
    Separator,
    Item {
        text: String,
        action: Action,
        /// It is the one that is on.
        on: bool,
        /// Picture subtitles are listed, and cannot be chosen.
        enabled: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    /// No file.
    #[default]
    Empty,
    /// A file that is not read far enough to know what it is.
    Opening,
    Video,
    /// Music, and also a file that cannot be played, which shows its message like music does.
    Music,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Shape {
    pub width: f32,
    pub height: f32,
    pub kind: Kind,
    pub duration: Option<f64>,
    pub list: bool,
    pub full_screen: bool,
    /// There are sound or subtitle tracks to choose from.
    pub tracks: bool,
    /// The recent files that the empty window has to show.
    pub recent: usize,
    /// There is a new version.
    pub update: bool,
}

#[derive(Debug, Default)]
pub struct Layout {
    pub title: Rect,
    /// Where the room for the name in the title bar ends.
    pub title_end: f32,
    /// The title bar has its own place, and does not lie over the picture.
    pub solid_title: bool,
    /// Where the picture or the cover go, and the controls at its bottom.
    pub stage: Rect,
    pub list: Option<Rect>,
    /// The time shows the length of the file too.
    pub length: bool,
    pub parts: Vec<(Part, Rect)>,
}

impl Layout {
    pub fn part(&self, wanted: Part) -> Option<Rect> {
        self.parts
            .iter()
            .find(|(part, _)| *part == wanted)
            .map(|(_, rect)| *rect)
    }

    /// The topmost part at a point. Later parts lie over earlier ones.
    pub fn at(&self, x: f32, y: f32) -> Option<Part> {
        self.parts
            .iter()
            .rev()
            .find(|(_, rect)| rect.contains(x, y))
            .map(|(part, _)| *part)
    }

    /// The speed menu above its button, when that is there. A window that is too low for one column
    /// under the title bar gets two.
    pub fn speed_menu(&self) -> Option<Rect> {
        let button = self.part(Part::Speed)?;
        let bottom = self.menu_bottom();
        let tall = SPEEDS.len() as f32 * MENU.1 + 2.0 * MENU_PADDING;
        let (width, height) = if bottom - tall >= TITLE_HEIGHT {
            (MENU.0, tall)
        } else {
            (
                2.0 * (MENU.0 - 2.0 * MENU_PADDING) + 2.0 * MENU_PADDING,
                (tall - 2.0 * MENU_PADDING) / 2.0 + 2.0 * MENU_PADDING,
            )
        };

        Some(Rect::new(
            button.right - width,
            bottom - height,
            width,
            height,
        ))
    }

    /// The tracks menu above its button, when that is there: as tall as its rows, or else as fits
    /// under the title bar.
    pub fn tracks_menu(&self, rows: &[Row]) -> Option<Rect> {
        let button = self.part(Part::Tracks)?;
        let bottom = self.menu_bottom();
        let tall = content_height(rows).min(bottom - TITLE_HEIGHT);

        Some(Rect::new(
            (button.right - TRACKS_WIDTH).max(0.0),
            bottom - tall,
            TRACKS_WIDTH,
            tall,
        ))
    }

    fn menu_bottom(&self) -> f32 {
        self.stage.bottom - BAR_HEIGHT - 8.0
    }
}

pub fn clock_text(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);

    if hours > 0 {
        return format!("{hours}:{minutes:02}:{seconds:02}");
    }

    format!("{minutes:02}:{seconds:02}")
}

/// The position, and what follows it: the length, or with `left` the time that is left.
pub fn time_text(position: f64, duration: Option<f64>, left: bool) -> (String, String) {
    let rest = match duration {
        // Rounded down separately, so that position and time left add up to the length.
        Some(duration) if left => {
            format!(
                " / -{}",
                clock_text(duration.floor() - position.floor().min(duration))
            )
        }
        Some(duration) => format!(" / {}", clock_text(duration)),
        None => String::new(),
    };

    (clock_text(position), rest)
}

pub fn speed_text(speed: f64) -> String {
    format!("{speed}\u{d7}")
}

/// What a control does, and the key that does the same. `on` is whether it plays, is muted, fills the
/// screen or shows the time left, for a control that switches this.
pub fn words(part: Part, on: bool) -> (&'static str, &'static str) {
    match part {
        Part::Play if on => ("Pause", "Space"),
        Part::Play => ("Play", "Space"),
        Part::Previous => ("Previous file", "P"),
        Part::Next => ("Next file", "N"),
        Part::Mute if on => ("Unmute", "M"),
        Part::Mute => ("Mute", "M"),
        Part::Volume => ("Volume", "\u{2191} \u{2193}"),
        Part::Seek => ("Position", "\u{2190} \u{2192}"),
        Part::Time if on => ("Show the length", ""),
        Part::Time => ("Show the time left", ""),
        Part::Speed => ("Speed", "[ ]"),
        Part::Files | Part::List => ("Files in this folder", "L"),
        Part::Tracks => ("Sound and subtitles", "T"),
        Part::FullScreen if on => ("Leave full screen", "F"),
        Part::FullScreen => ("Full screen", "F"),
        Part::Open => ("Open file", "Ctrl O"),
        Part::Minimize => ("Minimize", ""),
        Part::Maximize if on => ("Restore", ""),
        Part::Maximize => ("Maximize", ""),
        Part::Close => ("Close", ""),
        Part::Update | Part::Choice(_) | Part::Recent(_) => ("", ""),
    }
}

pub fn volume_text(volume: f32, muted: bool) -> String {
    match muted {
        true => "Muted".into(),
        false => format!("Volume {:.0} %", volume * 100.0),
    }
}

/// About the width of digits and punctuation at the size of the controls.
fn text_width(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            ':' | '.' | ' ' => 3.5,
            '/' | '-' => 5.5,
            _ => 7.2,
        })
        .sum()
}

/// Where the track of the seek bar runs, and that of the volume bar.
pub fn track(part: Part, rect: Rect) -> (f32, f32) {
    match part {
        Part::Volume => (rect.left + VOLUME_BAR.0, VOLUME_BAR.1),
        _ => (
            rect.left + SEEK_MARGIN,
            (rect.width() - 2.0 * SEEK_MARGIN).max(1.0),
        ),
    }
}

/// How far along a bar a point is, from 0 to 1.
pub fn fraction(part: Part, rect: Rect, x: f32) -> f64 {
    let (start, length) = track(part, rect);

    f64::from(((x - start) / length).clamp(0.0, 1.0))
}

/// What decides whether a control can do anything.
#[derive(Clone, Copy, Debug, Default)]
pub struct Situation {
    /// The place of the playing file in the list, and the length of the list.
    pub current: usize,
    pub count: usize,
    pub position: f64,
    pub duration: Option<f64>,
    /// The file cannot be played.
    pub failed: bool,
}

/// Whether a control can do anything now. Drawing, Tab, clicks and the right click menu ask here.
pub fn usable(part: Part, situation: &Situation) -> bool {
    match part {
        Part::Previous => playlist::previous(situation.current, situation.position).is_some(),
        Part::Next => situation.current + 1 < situation.count,
        Part::Seek => !situation.failed && situation.duration.is_some(),
        Part::Play | Part::Speed => !situation.failed,
        _ => true,
    }
}

/// The seek bar and the buttons at the bottom of `area`.
fn bar(layout: &mut Layout, shape: &Shape, area: Rect) {
    // The track is 8 pixels above the row, and its target is 24 high.
    let row_top = area.bottom - ROW_HEIGHT;
    layout.parts.push((
        Part::Seek,
        Rect::new(area.left, row_top - 20.0, area.width(), 24.0),
    ));

    // The widest text that the time can have, so that the buttons do not move while it plays.
    let (position, rest) = time_text(shape.duration.unwrap_or(0.0), shape.duration, true);
    let (position, rest) = (text_width(&position) + 14.0, text_width(&rest));
    let time_width = |length: bool| if length { position + rest } else { position };
    let speed = BUTTON.0 + 6.0;
    let video = shape.kind == Kind::Video;
    let mut volume = true;
    let mut faster = true;
    let mut skips = true;
    let mut length = true;

    // What a narrow window leaves out, in this order.
    for step in 0..4 {
        let buttons = 3 + usize::from(video) + usize::from(shape.tracks) + 2 * usize::from(skips);
        let needed = buttons as f32 * (BUTTON.0 + GAP)
            + time_width(length)
            + if volume { VOLUME_WIDTH + GAP } else { 0.0 }
            + if faster { speed + GAP } else { 0.0 }
            + 2.0 * EDGE;

        if needed <= area.width() {
            break;
        }

        match step {
            0 => volume = false,
            1 => faster = false,
            2 => skips = false,
            _ => length = false,
        }
    }

    let top = row_top + 4.0;
    let mut left = area.left + EDGE;
    let mut put = |layout: &mut Layout, part, width: f32| {
        layout
            .parts
            .push((part, Rect::new(left, top, width, BUTTON.1)));
        left += width + GAP;
    };
    put(layout, Part::Play, BUTTON.0);

    if skips {
        put(layout, Part::Previous, BUTTON.0);
        put(layout, Part::Next, BUTTON.0);
    }

    put(layout, Part::Mute, BUTTON.0);

    if volume {
        put(layout, Part::Volume, VOLUME_WIDTH);
    }

    put(layout, Part::Time, time_width(length));
    layout.length = length;

    let mut right = area.right - EDGE;
    let mut put = |layout: &mut Layout, part, width: f32| {
        right -= width;
        layout
            .parts
            .push((part, Rect::new(right, top, width, BUTTON.1)));
        right -= GAP;
    };

    if video {
        put(layout, Part::FullScreen, BUTTON.0);
    }

    put(layout, Part::Files, BUTTON.0);

    if shape.tracks {
        put(layout, Part::Tracks, BUTTON.0);
    }

    if faster {
        put(layout, Part::Speed, speed);
    }
}

/// The Open button, in the middle of the window, or at its top with the recent files below it.
fn empty(layout: &mut Layout, shape: &Shape) {
    let (width, height) = (shape.width, shape.height);

    if shape.recent == 0 {
        let left = ((width - EMPTY_WIDTH) / 2.0).round();
        let top = TITLE_HEIGHT + ((height - TITLE_HEIGHT - OPEN.1) / 2.0).round();
        layout
            .parts
            .push((Part::Open, Rect::new(left, top, OPEN.0, OPEN.1)));
        return;
    }

    let top = TITLE_HEIGHT + 10.0;
    let left = RECENT_MARGIN + 10.0;
    layout
        .parts
        .push((Part::Open, Rect::new(left, top, OPEN.0, OPEN.1)));
    let rows = top + OPEN.1 + 10.0;
    let room = ((height - RECENT_MARGIN - rows) / RECENT_ROW).max(0.0) as usize;

    for index in 0..shape.recent.min(room) {
        let row = Rect::new(
            RECENT_MARGIN,
            rows + index as f32 * RECENT_ROW,
            width - 2.0 * RECENT_MARGIN,
            RECENT_ROW,
        );
        layout.parts.push((Part::Recent(index), row));
    }
}

pub fn layout(shape: &Shape) -> Layout {
    let (width, height) = (shape.width, shape.height);
    let title = Rect::new(0.0, 0.0, width, TITLE_HEIGHT);
    let mut layout = Layout {
        title,
        solid_title: shape.kind != Kind::Video,
        stage: Rect::new(0.0, 0.0, width, height),
        ..Layout::default()
    };

    if shape.list && shape.kind != Kind::Empty {
        let below_music = height - SMALL.1;

        if shape.kind == Kind::Music && below_music >= LIST_HEADER + LIST_ROW {
            layout.stage.bottom = SMALL.1;
            layout.list = Some(Rect::new(0.0, SMALL.1, width, below_music));
        } else if !shape.full_screen && width >= LIST_BESIDE_FROM {
            layout.solid_title = true;
            layout.stage.right = width - LIST_WIDTH;
            layout.list = Some(Rect::new(
                width - LIST_WIDTH,
                TITLE_HEIGHT,
                LIST_WIDTH,
                height - TITLE_HEIGHT,
            ));
        } else {
            layout.list = Some(Rect::new(
                (width - LIST_WIDTH).max(0.0),
                TITLE_HEIGHT,
                LIST_WIDTH.min(width),
                height - TITLE_HEIGHT - BAR_HEIGHT,
            ));
        }
    }

    if layout.solid_title {
        layout.stage.top = TITLE_HEIGHT;
    }

    match shape.kind {
        Kind::Empty => empty(&mut layout, shape),
        Kind::Opening => {}
        Kind::Video | Kind::Music => {
            let stage = layout.stage;
            bar(&mut layout, shape, stage);
        }
    }

    if let Some(list) = layout.list {
        layout.parts.push((Part::List, list));
    }

    for (index, part) in [Part::Close, Part::Maximize, Part::Minimize]
        .into_iter()
        .enumerate()
    {
        let left = width - CAPTION_WIDTH * (index + 1) as f32;
        layout
            .parts
            .push((part, Rect::new(left, 0.0, CAPTION_WIDTH, TITLE_HEIGHT)));
    }

    layout.title_end = width - 3.0 * CAPTION_WIDTH;

    if shape.update {
        layout.title_end -= UPDATE_WIDTH;
        let button = Rect::new(layout.title_end, 0.0, UPDATE_WIDTH, TITLE_HEIGHT);
        layout.parts.push((Part::Update, button));
    }

    layout
}

/// The speeds go down the first column, then down the second.
pub fn menu_item(menu: Rect, index: usize) -> Rect {
    let columns = if menu.width() > MENU.0 { 2 } else { 1 };
    let rows = SPEEDS.len() / columns;
    let width = (menu.width() - 2.0 * MENU_PADDING) / columns as f32;

    Rect::new(
        menu.left + MENU_PADDING + (index / rows) as f32 * width,
        menu.top + MENU_PADDING + (index % rows) as f32 * MENU.1,
        width,
        MENU.1,
    )
}

fn height(row: &Row) -> f32 {
    match row {
        Row::Heading(_) => HEADING_HEIGHT,
        Row::Separator => SEPARATOR_HEIGHT,
        Row::Item { .. } => ITEM_HEIGHT,
    }
}

fn content_height(rows: &[Row]) -> f32 {
    rows.iter().map(height).sum::<f32>() + 2.0 * MENU_PADDING
}

/// The part of the menu that its rows show in.
pub fn tracks_view(menu: Rect) -> Rect {
    Rect {
        left: menu.left + MENU_PADDING,
        top: menu.top + MENU_PADDING,
        right: menu.right - MENU_PADDING,
        bottom: menu.bottom - MENU_PADDING,
    }
}

/// Where a row of a menu is that is scrolled by `scroll`.
pub fn tracks_row(menu: Rect, rows: &[Row], index: usize, scroll: f32) -> Rect {
    let view = tracks_view(menu);
    let above: f32 = rows[..index].iter().map(height).sum();

    Rect::new(
        view.left,
        view.top + above - scroll,
        view.width(),
        height(&rows[index]),
    )
}

/// The row under a point that can be chosen.
pub fn tracks_item_at(menu: Rect, rows: &[Row], x: f32, y: f32, scroll: f32) -> Option<usize> {
    if !tracks_view(menu).contains(x, y) {
        return None;
    }

    (0..rows.len()).find(|index| {
        is_choice(&rows[*index]) && tracks_row(menu, rows, *index, scroll).contains(x, y)
    })
}

pub fn is_choice(row: &Row) -> bool {
    matches!(row, Row::Item { enabled: true, .. })
}

pub fn clamp_menu_scroll(menu: Rect, rows: &[Row], scroll: f32) -> f32 {
    scroll.clamp(0.0, (content_height(rows) - menu.height()).max(0.0))
}

/// The scroll that shows the whole row, moved no more than that. The first choice also shows what
/// is above it.
pub fn reveal_row(menu: Rect, rows: &[Row], index: usize, scroll: f32) -> f32 {
    let top: f32 = rows[..index].iter().map(height).sum();
    let above = if rows[..index].iter().any(is_choice) {
        top
    } else {
        0.0
    };
    let lowest = top + height(&rows[index]) - tracks_view(menu).height();

    clamp_menu_scroll(menu, rows, scroll.clamp(lowest.min(above), above))
}

/// The choice `step` rows of choices away from `from`, which stays at the ends.
pub fn next_choice(rows: &[Row], from: usize, step: i32) -> usize {
    let choices: Vec<usize> = (0..rows.len()).filter(|i| is_choice(&rows[*i])).collect();
    let at = choices.iter().position(|one| *one >= from).unwrap_or(0) as i32;
    let at = (at + step).clamp(0, choices.len().saturating_sub(1) as i32);

    choices.get(at as usize).copied().unwrap_or(from)
}

/// The tooltip of a button: centred over it, within the stage, and above the seek bar.
pub fn tooltip(button: Rect, stage: Rect, width: f32) -> Rect {
    let left = ((button.left + button.right - width) / 2.0)
        .min(stage.right - width - 4.0)
        .max(4.0);
    let top = stage.bottom - TOOLTIP_LIFT - TOOLTIP_HEIGHT;

    Rect::new(left, top, width, TOOLTIP_HEIGHT)
}

/// The tooltip of a button in the title bar, below it.
pub fn title_tooltip(button: Rect, window_width: f32, width: f32) -> Rect {
    let left = button.left.min(window_width - width - 4.0).max(4.0);

    Rect::new(left, button.bottom + 2.0, width, TOOLTIP_HEIGHT)
}

/// The whole name of a row of the list: above the row, or below it where there is no room above.
pub fn list_tooltip(row: Rect, width: f32, height: f32) -> Rect {
    let above = row.top - height - 2.0;
    let top = if above >= 2.0 {
        above
    } else {
        row.bottom + 2.0
    };

    Rect::new((row.right - width - 4.0).max(4.0), top, width, height)
}

/// The rows of the list, below its header.
pub fn rows(list: Rect) -> Rect {
    Rect {
        top: list.top + LIST_HEADER,
        ..list
    }
}

pub fn row(list: Rect, index: usize, scroll: f32) -> Rect {
    Rect::new(
        list.left,
        list.top + LIST_HEADER + index as f32 * LIST_ROW - scroll,
        list.width(),
        LIST_ROW,
    )
}

pub fn row_at(list: Rect, y: f32, scroll: f32, count: usize) -> Option<usize> {
    let rows = rows(list);
    let index = ((y - rows.top + scroll) / LIST_ROW).floor();

    (y >= rows.top && y < rows.bottom && index >= 0.0 && (index as usize) < count)
        .then_some(index as usize)
}

pub fn clamp_scroll(list: Rect, scroll: f32, count: usize) -> f32 {
    scroll.clamp(
        0.0,
        (count as f32 * LIST_ROW - rows(list).height()).max(0.0),
    )
}

/// The scroll that shows the whole row, moved no more than that.
pub fn reveal(list: Rect, index: usize, scroll: f32, count: usize) -> f32 {
    let top = index as f32 * LIST_ROW;
    let lowest = top + LIST_ROW - rows(list).height();

    clamp_scroll(list, scroll.clamp(lowest.min(top), top), count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(width: f32, list: bool) -> Layout {
        layout(&Shape {
            width,
            height: 500.0,
            kind: Kind::Video,
            duration: Some(2538.0),
            list,
            ..Shape::default()
        })
    }

    #[test]
    fn a_narrow_window_leaves_parts_out_in_order() {
        let left_out = |width| {
            let layout = video(width, false);
            let missing: Vec<Part> = [Part::Volume, Part::Speed, Part::Previous]
                .into_iter()
                .filter(|part| layout.part(*part).is_none())
                .collect();

            (missing, layout.length)
        };

        let all = vec![Part::Volume, Part::Speed, Part::Previous];

        assert_eq!(left_out(600.0), (vec![], true));
        assert_eq!(left_out(420.0), (vec![Part::Volume], true));
        assert_eq!(left_out(340.0), (vec![Part::Volume, Part::Speed], true));
        assert_eq!(left_out(300.0), (all.clone(), true));
        assert_eq!(left_out(230.0), (all, false));
    }

    #[test]
    fn no_two_controls_overlap() {
        for width in [360.0, 420.0, 576.0, 700.0, 960.0, 1920.0] {
            let layout = video(width, false);

            for (index, (part, rect)) in layout.parts.iter().enumerate() {
                for (other, second) in &layout.parts[index + 1..] {
                    assert!(apart(*rect, *second), "{part:?} and {other:?} at {width}");
                }
            }
        }
    }

    #[test]
    fn the_list_stands_beside_a_wide_picture_and_lies_over_a_narrow_one() {
        let wide = video(960.0, true);
        assert_eq!((wide.stage.right, wide.solid_title), (710.0, true));
        assert_eq!(wide.part(Part::FullScreen).unwrap().right, 702.0);

        let narrow = video(600.0, true);
        assert_eq!((narrow.stage.right, narrow.solid_title), (600.0, false));
        assert_eq!(narrow.list.unwrap().bottom, 500.0 - BAR_HEIGHT);
    }

    #[test]
    fn music_keeps_its_controls_above_the_list() {
        let shape = Shape {
            width: 576.0,
            height: 440.0,
            kind: Kind::Music,
            duration: Some(247.0),
            list: true,
            ..Shape::default()
        };
        let layout = layout(&shape);

        assert_eq!(layout.list.unwrap(), Rect::new(0.0, 220.0, 576.0, 220.0));
        assert!(layout.part(Part::Play).unwrap().bottom <= 220.0);
        assert_eq!(layout.part(Part::FullScreen), None);
    }

    fn apart(a: Rect, b: Rect) -> bool {
        a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top
    }

    #[test]
    fn every_speed_can_be_chosen_in_a_low_window() {
        // Music at its smallest, the narrowest video with a speed button, and a tall window.
        for (width, height) in [(576.0, 220.0), (440.0, MINIMUM.1), (960.0, 500.0)] {
            let window = layout(&Shape {
                width,
                height,
                kind: Kind::Video,
                duration: Some(60.0),
                ..Shape::default()
            });
            let menu = window.speed_menu().unwrap();
            let items: Vec<Rect> = (0..SPEEDS.len()).map(|i| menu_item(menu, i)).collect();

            for (index, item) in items.iter().enumerate() {
                // Under the title bar, which takes clicks before the window sees them.
                assert!(item.top >= TITLE_HEIGHT && item.bottom <= height - BAR_HEIGHT);
                assert!(item.left >= 0.0 && item.right <= width);
                assert!(items[index + 1..].iter().all(|other| apart(*item, *other)));
            }
        }
    }

    #[test]
    fn targets_are_as_large_as_the_contract_says() {
        for (kind, width, height) in [
            (Kind::Video, MINIMUM.0, MINIMUM.1),
            (Kind::Video, 960.0, 500.0),
            (Kind::Music, SMALL.0, SMALL.1),
            (Kind::Empty, MINIMUM.0, MINIMUM.1),
        ] {
            let window = layout(&Shape {
                width,
                height,
                kind,
                duration: Some(60.0),
                ..Shape::default()
            });

            for (part, rect) in &window.parts {
                match part {
                    Part::Seek => assert!(rect.height() >= 24.0, "{rect:?}"),
                    Part::Minimize | Part::Maximize | Part::Close => {}
                    _ => assert!(
                        rect.width() >= 34.0 && rect.height() >= 32.0,
                        "{part:?} {rect:?}"
                    ),
                }
            }
        }
    }

    #[test]
    fn the_update_button_leaves_room_for_the_name_and_the_caption_buttons() {
        for (width, height) in [MINIMUM, SMALL, (1920.0, 1080.0)] {
            for kind in [Kind::Empty, Kind::Opening, Kind::Video, Kind::Music] {
                let shape = Shape {
                    width,
                    height,
                    kind,
                    duration: Some(60.0),
                    list: true,
                    update: true,
                    ..Shape::default()
                };
                let window = layout(&shape);
                let button = window.part(Part::Update).unwrap();

                for (part, rect) in &window.parts {
                    assert!(*part == Part::Update || apart(button, *rect), "{part:?}");
                }

                assert!(button.width() >= 34.0 && button.height() >= 32.0);
                assert_eq!(window.title_end, button.left);
                // At the smallest size too, the start of the name can be read.
                assert!(window.title_end >= 100.0, "{}", window.title_end);

                let without = layout(&Shape {
                    update: false,
                    ..shape
                });
                assert_eq!(without.part(Part::Update), None);
                let minimize = without.part(Part::Minimize).unwrap();
                assert_eq!(without.title_end, minimize.left);
            }
        }
    }

    #[test]
    fn the_empty_window_has_its_button_in_the_middle() {
        let window = layout(&Shape {
            width: 960.0,
            height: 500.0,
            ..Shape::default()
        });
        let open = window.part(Part::Open).unwrap();

        assert_eq!(open.left + EMPTY_WIDTH / 2.0, 480.0);
        assert_eq!((open.top + open.bottom) / 2.0, (TITLE_HEIGHT + 500.0) / 2.0);
    }

    #[test]
    fn a_tooltip_stays_above_the_seek_bar() {
        let window = video(960.0, false);
        let seek = window.part(Part::Seek).unwrap();

        for part in [Part::Play, Part::Speed, Part::FullScreen] {
            let tip = tooltip(window.part(part).unwrap(), window.stage, 150.0);
            assert!(tip.bottom <= seek.top, "{tip:?} {seek:?}");
        }
    }

    #[test]
    fn what_can_do_nothing_is_not_usable() {
        let first = Situation {
            count: 2,
            duration: Some(60.0),
            ..Situation::default()
        };
        let failed = Situation {
            failed: true,
            duration: None,
            ..first
        };
        let unusable = |situation: &Situation| -> Vec<Part> {
            [
                Part::Seek,
                Part::Play,
                Part::Previous,
                Part::Next,
                Part::Speed,
                Part::Mute,
            ]
            .into_iter()
            .filter(|part| !usable(*part, situation))
            .collect()
        };

        assert_eq!(unusable(&first), [Part::Previous]);
        assert_eq!(
            unusable(&failed),
            [Part::Seek, Part::Play, Part::Previous, Part::Speed]
        );
        let without_length = Situation {
            duration: None,
            position: 4.0,
            current: 1,
            ..first
        };
        assert_eq!(unusable(&without_length), [Part::Seek, Part::Next]);
    }

    #[test]
    fn the_list_scrolls_a_file_into_view_and_no_further_than_its_ends() {
        let list = Rect::new(0.0, 0.0, 250.0, LIST_HEADER + 100.0);

        assert_eq!(clamp_scroll(list, 1000.0, 10), 170.0);
        assert_eq!(clamp_scroll(list, -5.0, 10), 0.0);
        assert_eq!(reveal(list, 9, 0.0, 10), 170.0);
        assert_eq!(reveal(list, 0, 170.0, 10), 0.0);
        assert_eq!(reveal(list, 2, 27.0, 10), 27.0);
        assert_eq!(row_at(list, LIST_HEADER + 1.0, 54.0, 10), Some(2));
        assert_eq!(row_at(list, 10.0, 54.0, 10), None);
    }

    fn tracks(count: usize) -> Vec<Row> {
        let item = |index: usize, enabled: bool| Row::Item {
            text: format!("Track {index}"),
            action: Action::Sound(index),
            on: index == 0,
            enabled,
        };
        let mut rows = vec![Row::Heading("Sound")];
        rows.extend((0..count).map(|index| item(index, index != 1)));
        rows.push(Row::Separator);
        rows.push(item(count, true));

        rows
    }

    #[test]
    fn a_long_tracks_menu_stays_under_the_title_bar_and_scrolls_to_every_choice() {
        let rows = tracks(30);

        for (width, height) in [(MINIMUM.0, MINIMUM.1), (SMALL.0, SMALL.1), (960.0, 2000.0)] {
            let window = layout(&Shape {
                width,
                height,
                kind: Kind::Video,
                duration: Some(60.0),
                tracks: true,
                ..Shape::default()
            });
            let menu = window.tracks_menu(&rows).unwrap();
            assert!(menu.top >= TITLE_HEIGHT && menu.bottom <= height - BAR_HEIGHT);
            assert!(
                menu.left >= 0.0 && menu.right <= width,
                "{menu:?} at {width}"
            );

            let mut scroll = 0.0;

            for index in (0..rows.len()).filter(|i| is_choice(&rows[*i])) {
                scroll = reveal_row(menu, &rows, index, scroll);
                let row = tracks_row(menu, &rows, index, scroll);
                let view = tracks_view(menu);
                assert!(row.top >= view.top - 0.1 && row.bottom <= view.bottom + 0.1);
                let middle = (row.top + row.bottom) / 2.0;
                let found = tracks_item_at(menu, &rows, row.left + 1.0, middle, scroll);
                assert_eq!(found, Some(index));
            }
        }
    }

    #[test]
    fn headings_and_dimmed_rows_are_not_chosen() {
        // Sound, track 0, track 1 (dimmed), track 2, separator, track 3.
        let rows = tracks(3);
        let menu = Rect::new(0.0, 0.0, TRACKS_WIDTH, content_height(&rows));

        for (index, row) in rows.iter().enumerate() {
            let place = tracks_row(menu, &rows, index, 0.0);
            let found = tracks_item_at(menu, &rows, place.left + 1.0, place.top + 1.0, 0.0);
            assert_eq!(found, is_choice(row).then_some(index), "{row:?}");
        }

        assert_eq!(next_choice(&rows, 0, 0), 1);
        assert_eq!(next_choice(&rows, 1, 1), 3);
        assert_eq!(next_choice(&rows, 3, 1), 5);
        assert_eq!(next_choice(&rows, 5, 1), 5);
        assert_eq!(next_choice(&rows, 3, -1), 1);
        assert_eq!(next_choice(&rows, 2, 0), 3);
    }

    #[test]
    fn recent_files_fill_the_empty_window_below_its_button() {
        let window = |height, recent| {
            layout(&Shape {
                width: SMALL.0,
                height,
                recent,
                ..Shape::default()
            })
        };
        let rows = |layout: &Layout| {
            layout
                .parts
                .iter()
                .filter(|(part, _)| matches!(part, Part::Recent(_)))
                .count()
        };

        let small = window(SMALL.1, 50);
        assert_eq!(rows(&small), 4);
        assert!(small.part(Part::Recent(3)).unwrap().bottom <= SMALL.1);
        let open = small.part(Part::Open).unwrap();
        assert!(open.bottom <= small.part(Part::Recent(0)).unwrap().top);
        assert_eq!(rows(&window(MINIMUM.1, 50)), 3);
        assert_eq!(rows(&window(900.0, 2)), 2);
    }

    #[test]
    fn times_read_as_a_clock() {
        assert_eq!(
            time_text(964.9, Some(2538.0), false),
            ("16:04".into(), " / 42:18".into())
        );
        assert_eq!(time_text(964.9, Some(2538.0), true).1, " / -26:14");
        assert_eq!(time_text(3730.0, None, true), ("1:02:10".into(), "".into()));
        assert_eq!(speed_text(1.0), "1\u{d7}");
        assert_eq!(speed_text(1.25), "1.25\u{d7}");
    }
}
