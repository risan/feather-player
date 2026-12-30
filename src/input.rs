//! What keys mean, and the order in which Tab moves through the controls.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_BACK, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F11, VK_HOME, VK_LEFT,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_NEXT, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};

use crate::layout::{self, Layout, Part, Situation};
use crate::playlist::Repeat;
use crate::sys::SECOND;

pub const SEEK_STEP: f64 = 5.0;
pub const LONG_SEEK_STEP: f64 = 60.0;
pub const VOLUME_STEP: f32 = 0.05;
/// Seconds that one press moves the subtitles.
pub const SUBTITLE_STEP: f64 = 0.1;
/// Seconds that one press moves the sound of a film.
pub const SOUND_STEP: f64 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    TogglePlay,
    Seek(f64),
    Start,
    /// A little before the end, which would go on to the next song.
    End,
    /// To this part of the file, from 0 to 1.
    Part(f64),
    Volume(f32),
    Mute,
    FullScreen,
    /// Closes the menu, then the list, then full screen.
    Escape,
    Next,
    Previous,
    /// One speed slower or faster.
    Faster(i32),
    Speed(f64),
    /// One picture on, or back. It pauses first.
    Step(bool),
    /// Plays the link on the clipboard.
    Paste,
    List,
    Open,
    /// Opens the newest recent file, or asks for one when there is none.
    OpenRecent,
    Close,
    /// Shows what the keys do.
    Keys,
    /// Moves the focus to the next control, or back.
    Focus(bool),
    /// Uses the control that has the focus.
    Press,
    /// Moves in the menu or the list.
    Move(i32),
    /// Opens or closes the menu of sound and subtitles.
    Tracks,
    NextSound,
    /// The next subtitle track, none included.
    NextSubtitle,
    /// Shows the subtitles this many seconds later.
    Shift(f64),
    /// Plays the sound this many seconds later.
    ShiftSound(f64),
    /// To the next chapter, or back.
    Chapter(bool),
    /// Saves the picture that shows as a file.
    SavePicture,
    /// Keeps the window above the others, or lets it go.
    OnTop,
    Repeat(Repeat),
    /// The next way to repeat.
    NextRepeat,
}

/// What has the focus, as far as the arrows care.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Arrows {
    #[default]
    Playback,
    Volume,
    Menu,
    List,
}

fn arrow(key: VIRTUAL_KEY, control: bool, arrows: Arrows) -> Command {
    let forward = key == VK_RIGHT || key == VK_UP;
    let sign = if forward { 1.0 } else { -1.0 };

    match (arrows, key) {
        (Arrows::Menu | Arrows::List, VK_UP) => Command::Move(-1),
        (Arrows::Menu | Arrows::List, VK_DOWN) => Command::Move(1),
        (Arrows::Volume, _) | (_, VK_UP | VK_DOWN) => Command::Volume(VOLUME_STEP * sign as f32),
        _ if control => Command::Seek(LONG_SEEK_STEP * sign),
        _ => Command::Seek(SEEK_STEP * sign),
    }
}

/// What a key does. `repeated` is true while it is held down, `empty` while there is no file.
pub fn command(
    key: VIRTUAL_KEY,
    control: bool,
    shift: bool,
    repeated: bool,
    focused: bool,
    empty: bool,
    arrows: Arrows,
) -> Option<Command> {
    let letter = |letter: u8| VIRTUAL_KEY(u16::from(letter));

    match key {
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => return Some(arrow(key, control, arrows)),
        VK_TAB => return Some(Command::Focus(shift)),
        // Held, they move the sound or the subtitles on.
        key if key == letter(b'G') && !control && shift => {
            return Some(Command::ShiftSound(-SOUND_STEP));
        }
        key if key == letter(b'H') && !control && shift => {
            return Some(Command::ShiftSound(SOUND_STEP));
        }
        key if key == letter(b'G') && !control => return Some(Command::Shift(-SUBTITLE_STEP)),
        key if key == letter(b'H') && !control => return Some(Command::Shift(SUBTITLE_STEP)),
        _ => {}
    }

    // Everything else acts once for each press.
    if repeated {
        return None;
    }

    // Windows would make an application command of these, but not for every keyboard.
    if let Some(command) = media_key(key) {
        return Some(command);
    }

    Some(match key {
        VK_SPACE | VK_RETURN if focused => Command::Press,
        VK_SPACE if empty => Command::Open,
        VK_RETURN if empty => Command::OpenRecent,
        VK_SPACE => Command::TogglePlay,
        VK_F1 => Command::Keys,
        VK_HOME => Command::Start,
        VK_ESCAPE => Command::Escape,
        VK_F11 => Command::FullScreen,
        VK_NEXT => Command::Next,
        VK_PRIOR => Command::Previous,
        VK_BACK => Command::Speed(1.0),
        key if key == letter(b'O') && control => Command::Open,
        key if (key == letter(b'W') || key == letter(b'Q')) && control => Command::Close,
        key if key == letter(b'V') && control => Command::Paste,
        key if key == letter(b'T') && control => Command::OnTop,
        key if key == letter(b'S') && control => Command::SavePicture,
        _ if control => return None,
        VK_END if !shift => Command::End,
        VIRTUAL_KEY(digit @ 0x30..=0x39) if !shift => Command::Part(f64::from(digit - 0x30) / 10.0),
        key if key == letter(b'K') => Command::TogglePlay,
        key if key == letter(b'M') => Command::Mute,
        key if key == letter(b'F') => Command::FullScreen,
        key if key == letter(b'N') && shift => Command::Chapter(true),
        key if key == letter(b'P') && shift => Command::Chapter(false),
        key if key == letter(b'N') => Command::Next,
        key if key == letter(b'P') => Command::Previous,
        key if key == letter(b'L') => Command::List,
        key if key == letter(b'T') => Command::Tracks,
        key if key == letter(b'R') => Command::NextRepeat,
        key if key == letter(b'A') => Command::NextSound,
        key if key == letter(b'S') => Command::NextSubtitle,
        _ => return None,
    })
}

/// Keys that are known by what they type, which differs between keyboards.
pub fn character(character: char) -> Option<Command> {
    match character {
        '[' => Some(Command::Faster(-1)),
        ']' => Some(Command::Faster(1)),
        ',' => Some(Command::Step(false)),
        '.' => Some(Command::Step(true)),
        '?' => Some(Command::Keys),
        _ => None,
    }
}

const ORDER: [Part; 13] = [
    Part::Open,
    Part::Seek,
    Part::Play,
    Part::Previous,
    Part::Next,
    Part::Mute,
    Part::Volume,
    Part::Time,
    Part::Speed,
    Part::Tracks,
    Part::Files,
    Part::FullScreen,
    Part::List,
];

/// What a media key of the keyboard does.
pub fn media_key(key: VIRTUAL_KEY) -> Option<Command> {
    match key {
        VK_MEDIA_PLAY_PAUSE => Some(Command::TogglePlay),
        VK_MEDIA_NEXT_TRACK => Some(Command::Next),
        VK_MEDIA_PREV_TRACK => Some(Command::Previous),
        _ => None,
    }
}

/// The media keys of the last moment. One press can come both to the window that has the focus and
/// through the media controls of Windows, in any order.
#[derive(Default)]
pub struct MediaKeys(Vec<(Command, bool, i64)>);

impl MediaKeys {
    /// Whether this press was acted on already, when it came the other way. Each press is the second
    /// half of one other at most, so that fast presses all count. `acts` is whether it would do
    /// something: one that does nothing waits for no second half.
    pub fn came_already(
        &mut self,
        command: Command,
        by_overlay: bool,
        acts: bool,
        now: i64,
    ) -> bool {
        self.0.retain(|(_, _, at)| now - at < SECOND as i64 / 2);
        let first = self
            .0
            .iter()
            .position(|(one, other, _)| *one == command && *other != by_overlay);

        match first {
            Some(index) => {
                self.0.remove(index);
            }
            None if acts => self.0.push((command, by_overlay, now)),
            None => {}
        }

        first.is_some()
    }
}

/// The controls that are there, in the order that Tab goes through them. The recent files of the empty
/// window follow its button, and the title bar comes last.
pub fn tab_order(layout: &Layout) -> impl Iterator<Item = Part> {
    let late = |part: &Part| matches!(part, Part::Recent(_) | Part::Update);

    ORDER
        .into_iter()
        .filter(|part| layout.part(*part).is_some())
        .chain(layout.parts.iter().map(|(part, _)| *part).filter(late))
}

/// The control that Tab goes to from `focus`. What can do nothing is passed over.
pub fn next_focus(
    layout: &Layout,
    situation: &Situation,
    focus: Option<Part>,
    back: bool,
) -> Option<Part> {
    let there: Vec<Part> = tab_order(layout)
        .filter(|part| layout::usable(*part, situation))
        .collect();
    let count = there.len();

    if count == 0 {
        return None;
    }

    let at = focus.and_then(|focus| there.iter().position(|part| *part == focus));
    let next = match at {
        Some(at) if back => (at + count - 1) % count,
        Some(at) => (at + 1) % count,
        None if back => count - 1,
        None => 0,
    };

    Some(there[next])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Kind, Shape, layout};

    fn key(key: VIRTUAL_KEY, control: bool, arrows: Arrows) -> Option<Command> {
        command(
            key,
            control,
            false,
            false,
            arrows != Arrows::Playback,
            false,
            arrows,
        )
    }

    #[test]
    fn arrows_seek_and_turn_the_volume_until_something_else_has_them() {
        use Arrows::*;

        assert_eq!(key(VK_LEFT, false, Playback), Some(Command::Seek(-5.0)));
        assert_eq!(key(VK_RIGHT, true, Playback), Some(Command::Seek(60.0)));
        assert_eq!(key(VK_UP, false, Playback), Some(Command::Volume(0.05)));
        assert_eq!(key(VK_LEFT, false, Volume), Some(Command::Volume(-0.05)));
        assert_eq!(key(VK_DOWN, false, Menu), Some(Command::Move(1)));
        assert_eq!(key(VK_UP, false, List), Some(Command::Move(-1)));
        assert_eq!(key(VK_RIGHT, false, List), Some(Command::Seek(5.0)));
    }

    #[test]
    fn a_held_key_repeats_only_what_moves() {
        let held = |key| command(key, false, false, true, false, false, Arrows::Playback);

        assert_eq!(held(VK_SPACE), None);
        assert_eq!(held(VK_RIGHT), Some(Command::Seek(5.0)));
        assert_eq!(held(VK_TAB), Some(Command::Focus(false)));
    }

    #[test]
    fn shift_and_control_make_other_keys_of_some_letters() {
        let press = |letter: u8, control, shift, held| {
            let key = VIRTUAL_KEY(u16::from(letter));

            command(key, control, shift, held, false, false, Arrows::Playback)
        };

        assert_eq!(
            press(b'N', false, true, false),
            Some(Command::Chapter(true))
        );
        assert_eq!(
            press(b'P', false, true, false),
            Some(Command::Chapter(false))
        );
        assert_eq!(press(b'N', false, false, false), Some(Command::Next));
        assert_eq!(press(b'S', true, false, false), Some(Command::SavePicture));
        // Held, the sound moves on.
        assert_eq!(
            press(b'H', false, true, true),
            Some(Command::ShiftSound(0.05))
        );
        assert_eq!(press(b'H', false, false, true), Some(Command::Shift(0.1)));
        assert_eq!(press(b'S', true, false, true), None);
    }

    #[test]
    fn a_media_key_of_the_keyboard_acts_once_for_each_press() {
        let press = |key| command(key, false, false, false, false, false, Arrows::Playback);

        assert_eq!(press(VK_MEDIA_PLAY_PAUSE), Some(Command::TogglePlay));
        assert_eq!(press(VK_MEDIA_NEXT_TRACK), Some(Command::Next));
        assert_eq!(press(VK_MEDIA_PREV_TRACK), Some(Command::Previous));
        assert_eq!(
            command(
                VK_MEDIA_PLAY_PAUSE,
                false,
                false,
                true,
                false,
                false,
                Arrows::Playback
            ),
            None
        );
    }

    #[test]
    fn a_media_key_that_comes_twice_counts_once() {
        let half = SECOND as i64 / 2;
        // One press, in either order.
        let mut keys = MediaKeys::default();
        assert!(!keys.came_already(Command::Next, false, true, 0));
        assert!(keys.came_already(Command::Next, true, true, 1));
        assert!(!keys.came_already(Command::Next, true, true, 2));
        assert!(keys.came_already(Command::Next, false, true, 3));

        // Two fast presses, which come both one way first.
        let twice = [false, false, true, true];
        let came = twice.map(|by_overlay| keys.came_already(Command::Next, by_overlay, true, 4));
        assert_eq!(came, twice);

        // Another key, one that did nothing, and one that comes too late are presses of their own.
        assert!(!keys.came_already(Command::Next, true, true, 5));
        assert!(!keys.came_already(Command::TogglePlay, false, false, 6));
        assert!(!keys.came_already(Command::TogglePlay, true, true, 7));
        assert!(!keys.came_already(Command::TogglePlay, false, true, 7 + half));
    }

    #[test]
    fn space_presses_what_has_the_focus() {
        assert_eq!(
            key(VK_SPACE, false, Arrows::Playback),
            Some(Command::TogglePlay)
        );
        assert_eq!(key(VK_SPACE, false, Arrows::Volume), Some(Command::Press));
        assert_eq!(
            key(VIRTUAL_KEY(u16::from(b'O')), true, Arrows::Playback),
            Some(Command::Open)
        );
        assert_eq!(
            key(VIRTUAL_KEY(u16::from(b'M')), true, Arrows::Playback),
            None
        );
    }

    #[test]
    fn a_digit_goes_to_its_tenth_but_not_with_a_modifier() {
        let press = |key: u8, control, shift| {
            let key = VIRTUAL_KEY(u16::from(key));

            command(key, control, shift, false, false, false, Arrows::Playback)
        };

        assert_eq!(press(b'0', false, false), Some(Command::Part(0.0)));
        assert_eq!(press(b'7', false, false), Some(Command::Part(0.7)));
        // A German keyboard types `[` and `]` so, and a French one the digits with Shift.
        assert_eq!(press(b'8', true, false), None);
        assert_eq!(press(b'8', false, true), None);
        assert_eq!(press(b'W', true, false), Some(Command::Close));
        assert_eq!(press(b'W', false, false), None);
    }

    #[test]
    fn space_and_enter_open_something_only_in_an_empty_window_without_focus() {
        let press =
            |key, focused| command(key, false, false, false, focused, true, Arrows::Playback);

        assert_eq!(press(VK_SPACE, false), Some(Command::Open));
        assert_eq!(press(VK_RETURN, false), Some(Command::OpenRecent));
        assert_eq!(press(VK_RETURN, true), Some(Command::Press));
        assert_eq!(key(VK_RETURN, false, Arrows::Playback), None);
    }

    #[test]
    fn tab_goes_round_the_controls_that_are_there() {
        let layout = layout(&Shape {
            width: 310.0,
            height: 220.0,
            kind: Kind::Music,
            ..Shape::default()
        });

        let song = Situation {
            count: 1,
            duration: Some(60.0),
            ..Situation::default()
        };
        let next = |situation, focus, back| next_focus(&layout, &situation, focus, back);

        assert_eq!(next(song, None, false), Some(Part::Seek));
        // This window is too narrow for the volume bar.
        assert_eq!(next(song, Some(Part::Mute), false), Some(Part::Time));
        assert_eq!(next(song, Some(Part::Seek), true), Some(Part::Files));

        let failed = Situation {
            failed: true,
            duration: None,
            ..song
        };
        assert_eq!(next(failed, None, false), Some(Part::Mute));
        assert_eq!(next_focus(&Layout::default(), &song, None, false), None);

        // An update comes after everything else.
        let empty = crate::layout::layout(&Shape {
            width: 576.0,
            height: 220.0,
            recent: 1,
            update: true,
            ..Shape::default()
        });
        let next = |focus| next_focus(&empty, &Situation::default(), Some(focus), false);
        assert_eq!(next(Part::Recent(0)), Some(Part::Update));
        assert_eq!(next(Part::Update), Some(Part::Open));
    }
}
