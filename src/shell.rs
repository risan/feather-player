//! What Feather asks of the Windows shell: the open dialog, dropped files, the right click menu and
//! showing a file in Explorer.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Foundation::{HGLOBAL, HWND, POINT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
use windows::Win32::UI::Shell::{
    DragFinish, DragQueryFileW, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FileOpenDialog, HDROP, IFileOpenDialog, SHOpenFolderAndSelectItems,
    SHParseDisplayName, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::chapters::Chapter;
use crate::input::{Command, SOUND_STEP, SUBTITLE_STEP};
use crate::layout::{Action, Row, SPEEDS, clock_text, speed_text};
use crate::playlist::{MUSIC, Repeat, VIDEO};
use crate::sys::Com;
use crate::update::Version;
use crate::web;

/// The files that the user chose, or none when the dialog was cancelled.
pub fn choose_files(window: HWND) -> Vec<PathBuf> {
    let _com = Com::apartment();
    let types: Vec<String> = VIDEO
        .iter()
        .chain(&MUSIC)
        .map(|extension| format!("*.{extension}"))
        .collect();

    ask(
        window,
        w!("Video and music"),
        &types.join(";"),
        FOS_ALLOWMULTISELECT,
    )
    .unwrap_or_default()
}

/// The subtitle file that the user chose.
pub fn choose_subtitle(window: HWND) -> Option<PathBuf> {
    let _com = Com::apartment();
    let types = "*.srt;*.ass;*.ssa;*.vtt";

    ask(window, w!("Subtitles"), types, Default::default())
        .ok()?
        .pop()
}

fn ask(
    window: HWND,
    name: PCWSTR,
    types: &str,
    more: FILEOPENDIALOGOPTIONS,
) -> Result<Vec<PathBuf>> {
    let types = HSTRING::from(types);
    let filters = [
        COMDLG_FILTERSPEC {
            pszName: name,
            pszSpec: PCWSTR(types.as_ptr()),
        },
        COMDLG_FILTERSPEC {
            pszName: w!("All files"),
            pszSpec: w!("*.*"),
        },
    ];

    // SAFETY: COM is on this thread. The filter texts live until the dialog is gone, and every
    // name that the shell returns is freed with its allocator.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()?;
        dialog.SetOptions(options | more | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;
        dialog.SetFileTypes(&filters)?;
        // Fails when the user cancels.
        dialog.Show(Some(window))?;
        let items = dialog.GetResults()?;
        let mut files = Vec::new();

        for index in 0..items.GetCount()? {
            let name = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            files.push(PathBuf::from(OsString::from_wide(name.as_wide())));
            CoTaskMemFree(Some(name.0.cast()));
        }

        Ok(files)
    }
}

/// The files of a WM_DROPFILES message.
///
/// # Safety
/// `drop` must be the handle of such a message, which is finished here.
pub unsafe fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
    // SAFETY: each query for a name gets a buffer of the length that the query before returned,
    // plus the NUL.
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        let files = (0..count)
            .map(|index| {
                let length = DragQueryFileW(drop, index, None) as usize;
                let mut name = vec![0; length + 1];
                DragQueryFileW(drop, index, Some(&mut name));
                name.truncate(length);

                PathBuf::from(OsString::from_wide(&name))
            })
            .collect();
        DragFinish(drop);

        files
    }
}

/// Opens the file's folder with the file selected. The file itself is not opened or run.
pub fn show_in_explorer(path: &Path) {
    let path = HSTRING::from(path.as_os_str());

    // The folder can be on a network that is slow to answer.
    std::thread::spawn(move || {
        let _com = Com::apartment();
        let mut item: *mut ITEMIDLIST = std::ptr::null_mut();

        // SAFETY: the list that the shell returns is used once and freed with its allocator.
        unsafe {
            if SHParseDisplayName(&path, None, &mut item, 0, None).is_ok() {
                SHOpenFolderAndSelectItems(item, None, 0).ok();
                CoTaskMemFree(Some(item.cast()));
            }
        }
    });
}

/// Opens a page in the user's browser.
pub fn open_page(address: String) {
    // Starting a browser can take a while.
    std::thread::spawn(move || {
        let _com = Com::apartment();
        // SAFETY: the texts live through the call.
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(address),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    });
}

/// What the right click menu shows as it is now.
pub struct MenuState {
    pub file: bool,
    pub playing: bool,
    /// The file can be played at all.
    pub playable: bool,
    pub video: bool,
    pub previous: bool,
    pub next: bool,
    pub list: bool,
    pub full_screen: bool,
    pub on_top: bool,
    pub speed: f64,
    pub repeat: Repeat,
    /// The rows of the tracks menu.
    pub tracks: Vec<Row>,
    /// How many seconds later than usual the subtitles show.
    pub delay: f64,
    /// The same for the sound, of a film that has some.
    pub sound_delay: Option<f64>,
    pub chapters: Arc<Vec<Chapter>>,
    /// The one that plays.
    pub chapter: Option<usize>,
    /// The words of the update button, and whether it can be pressed.
    pub update: Option<(String, bool)>,
    /// No check for updates is under way.
    pub can_check: bool,
    pub daily: bool,
    /// Explorer offers Feather in "Open with".
    pub open_with: bool,
}

/// What an item of the right click menu does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chosen {
    Command(Command),
    Track(Action),
    Chapter(usize),
    ShowInExplorer,
    /// What the update button does.
    Update,
    CheckForUpdates,
    CheckDaily,
    OpenWith,
}

/// What the items of a menu and of its submenus do. The number of an item is its place here, from 1.
struct Items<T>(Vec<T>);

impl<T> Items<T> {
    fn add(
        &mut self,
        menu: HMENU,
        text: &str,
        does: T,
        enabled: bool,
        checked: bool,
    ) -> Result<()> {
        let mut flags = MF_STRING;

        if !enabled {
            flags |= MF_GRAYED;
        }

        if checked {
            flags |= MF_CHECKED;
        }

        self.0.push(does);
        // One alone would underline the next letter. Names of tracks and chapters can have it.
        let text = HSTRING::from(text.replace('&', "&&"));
        // SAFETY: the menu is live and the text is copied.
        unsafe { AppendMenuW(menu, flags, self.0.len(), &text) }
    }
}

fn separate(menu: HMENU) -> Result<()> {
    // SAFETY: the menu is live.
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, None) }
}

/// Adds a submenu that `fill` fills. It belongs to `menu` once it is there, and until then to this
/// function.
fn add_submenu(menu: HMENU, title: &str, fill: impl FnOnce(HMENU) -> Result<()>) -> Result<()> {
    // SAFETY: both menus are live, and the submenu is destroyed when `menu` does not take it.
    unsafe {
        let submenu = CreatePopupMenu()?;
        let added = fill(submenu)
            .and_then(|()| AppendMenuW(menu, MF_POPUP, submenu.0 as usize, &HSTRING::from(title)));

        if added.is_err() {
            DestroyMenu(submenu).ok();
        }

        added
    }
}

/// The items that move the subtitles, or the sound with Shift.
fn add_delay(items: &mut Items<Chosen>, menu: HMENU, delay: f64, sound: bool) -> Result<()> {
    let (step, digits, keys) = match sound {
        true => (SOUND_STEP, 2, "Shift+"),
        false => (SUBTITLE_STEP, 1, ""),
    };
    let shift = |seconds| {
        Chosen::Command(match sound {
            true => Command::ShiftSound(seconds),
            false => Command::Shift(seconds),
        })
    };
    let earlier = format!("Earlier by {step} s\t{keys}G");
    items.add(menu, &earlier, shift(-step), true, false)?;
    let later = format!("Later by {step} s\t{keys}H");
    items.add(menu, &later, shift(step), true, false)?;

    if delay != 0.0 {
        let text = format!("Reset the delay of {delay:+.digits$} s");
        items.add(menu, &text, shift(-delay), true, false)?;
    }

    Ok(())
}

/// Adds one submenu for the sound and one for the subtitles, when the file has them.
fn add_tracks(items: &mut Items<Chosen>, menu: HMENU, state: &MenuState) -> Result<()> {
    // Only several sound tracks have rows, and one alone can be moved too.
    if let Some(delay) = state.sound_delay
        && state.tracks.first() != Some(&Row::Heading("Sound"))
    {
        add_submenu(menu, "Sound", |submenu| {
            add_delay(items, submenu, delay, true)
        })?;
    }

    for group in state.tracks.split(|row| *row == Row::Separator) {
        let Some((Row::Heading(name), rows)) = group.split_first() else {
            continue;
        };
        let subtitles = *name == "Subtitles";
        let key = if subtitles { "S" } else { "A" };

        add_submenu(menu, &format!("{name}\t{key}"), |submenu| {
            for row in rows {
                if let Row::Item {
                    text,
                    action,
                    on,
                    enabled,
                } = row
                {
                    items.add(submenu, text, Chosen::Track(*action), *enabled, *on)?;
                }
            }

            let delay = match subtitles {
                true => Some(state.delay),
                false => state.sound_delay,
            };

            if let Some(delay) = delay {
                separate(submenu)?;
                add_delay(items, submenu, delay, !subtitles)?;
            }

            Ok(())
        })?;
    }

    Ok(())
}

fn fill(items: &mut Items<Chosen>, menu: HMENU, state: &MenuState) -> Result<()> {
    let play = if state.playing { "Pause" } else { "Play" };
    let full = if state.full_screen {
        "Leave full screen"
    } else {
        "Full screen"
    };
    let command = Chosen::Command;
    let playable = state.playable;

    items.add(
        menu,
        "Open\u{2026}\tCtrl+O",
        command(Command::Open),
        true,
        false,
    )?;
    items.add(
        menu,
        "Play the copied link\tCtrl+V",
        command(Command::Paste),
        true,
        false,
    )?;
    separate(menu)?;
    items.add(
        menu,
        &format!("{play}\tSpace"),
        command(Command::TogglePlay),
        playable,
        false,
    )?;
    items.add(
        menu,
        "Previous\tP",
        command(Command::Previous),
        state.previous,
        false,
    )?;
    items.add(menu, "Next\tN", command(Command::Next), state.next, false)?;
    add_submenu(menu, "Speed\t[ ]", |speeds| {
        SPEEDS.into_iter().try_for_each(|speed| {
            let on = speed == state.speed;
            items.add(
                speeds,
                &speed_text(speed),
                command(Command::Speed(speed)),
                playable,
                on,
            )
        })
    })?;
    add_submenu(menu, "Repeat\tR", |ways| {
        Repeat::ALL.into_iter().try_for_each(|repeat| {
            let on = repeat == state.repeat;
            items.add(
                ways,
                repeat.name(),
                command(Command::Repeat(repeat)),
                true,
                on,
            )
        })
    })?;

    if !state.chapters.is_empty() {
        add_submenu(menu, "Chapters\tShift+N, P", |submenu| {
            let chapters = state.chapters.iter().enumerate();

            for (index, chapter) in chapters {
                let text = format!("{}\t{}", chapter.name, clock_text(chapter.start));
                let on = state.chapter == Some(index);
                items.add(submenu, &text, Chosen::Chapter(index), true, on)?;
            }

            Ok(())
        })?;
    }

    add_tracks(items, menu, state)?;
    separate(menu)?;
    items.add(
        menu,
        "Files in this folder\tL",
        command(Command::List),
        state.file,
        state.list,
    )?;
    items.add(
        menu,
        &format!("{full}\tF"),
        command(Command::FullScreen),
        state.video,
        false,
    )?;
    items.add(
        menu,
        "Save the picture\tCtrl+S",
        command(Command::SavePicture),
        state.video,
        false,
    )?;
    items.add(
        menu,
        "Always on top\tCtrl+T",
        command(Command::OnTop),
        true,
        state.on_top,
    )?;
    items.add(
        menu,
        "Show in Explorer",
        Chosen::ShowInExplorer,
        state.file,
        false,
    )?;
    items.add(menu, "Keys\tF1", command(Command::Keys), true, false)?;
    separate(menu)?;
    items.add(
        menu,
        "Offer Feather in \"Open with\"",
        Chosen::OpenWith,
        true,
        state.open_with,
    )?;
    let version = HSTRING::from(format!("Feather Player {}", Version::current()));
    // Only to be read.
    // SAFETY: the menu is live and the text is copied.
    unsafe { AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &version)? };

    if let Some((words, usable)) = &state.update {
        items.add(menu, words, Chosen::Update, *usable, false)?;
    }

    items.add(
        menu,
        "Check for updates",
        Chosen::CheckForUpdates,
        state.can_check,
        false,
    )?;
    items.add(
        menu,
        "Check for updates daily",
        Chosen::CheckDaily,
        true,
        state.daily,
    )
}

/// The text on the clipboard, unless it is too long for a link.
pub fn copied_text(window: HWND) -> Option<String> {
    // Another program can hold it for a moment, such as one that keeps what was copied.
    let open = || {
        // SAFETY: the window is live. It is closed below.
        unsafe { OpenClipboard(Some(window)) }.is_ok()
    };
    let opened = (0..10).any(|_| {
        open() || {
            std::thread::sleep(Duration::from_millis(10));

            false
        }
    });

    if !opened {
        return None;
    }

    // SAFETY: the data belongs to the clipboard and stays until it is closed. It is a text that ends
    // in NUL within the size of its memory.
    unsafe {
        let text = GetClipboardData(u32::from(CF_UNICODETEXT.0))
            .ok()
            .and_then(|data| {
                let memory = HGLOBAL(data.0);
                let start = GlobalLock(memory).cast::<u16>();

                if start.is_null() {
                    return None;
                }

                let size = (GlobalSize(memory) / 2).min(web::LONGEST + 1);
                let all = std::slice::from_raw_parts(start, size);
                let end = all.iter().position(|unit| *unit == 0);
                let text = end.map(|end| String::from_utf16_lossy(&all[..end]));
                GlobalUnlock(memory).ok();

                text
            });
        CloseClipboard().ok();

        text
    }
}

/// Shows a menu at a point of the screen, waits until it is closed, and returns what the chosen item
/// does.
fn pick<T: Copy>(
    window: HWND,
    point: POINT,
    fill: impl FnOnce(&mut Items<T>, HMENU) -> Result<()>,
) -> Option<T> {
    let mut items = Items(Vec::new());

    // SAFETY: the menu is destroyed here with its submenus, and the window is live. With
    // TPM_RETURNCMD the number of the chosen item is returned, or 0.
    let chosen = unsafe {
        let menu = CreatePopupMenu().ok()?;
        let chosen = fill(&mut items, menu).ok().map(|()| {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                None,
                window,
                None,
            )
            .0
        });
        DestroyMenu(menu).ok();

        usize::try_from(chosen?).ok()?
    };

    items.0.get(chosen.checked_sub(1)?).copied()
}

/// The menu of a right click.
pub fn context_menu(window: HWND, point: POINT, state: &MenuState) -> Option<Chosen> {
    pick(window, point, |items, menu| fill(items, menu, state))
}

/// What the right click menu of a recent file does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecentChoice {
    Remove,
    Clear,
}

pub fn recent_menu(window: HWND, point: POINT) -> Option<RecentChoice> {
    pick(window, point, |items, menu| {
        items.add(
            menu,
            "Remove from the list",
            RecentChoice::Remove,
            true,
            false,
        )?;
        items.add(menu, "Clear the list", RecentChoice::Clear, true, false)
    })
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Threading::{GR_USEROBJECTS, GetCurrentProcess, GetGuiResources};

    use super::*;

    #[test]
    fn a_submenu_that_cannot_be_added_is_not_left_behind() {
        // SAFETY: a plain query of this process.
        let menus = || unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) };
        // No menu takes it.
        let add = || {
            add_submenu(HMENU::default(), "Speed", |menu| {
                Items(Vec::new()).add(menu, "1", (), true, false)
            })
        };
        // Loads what menus need.
        assert!(add().is_err());
        let before = menus();

        for _ in 0..100 {
            assert!(add().is_err());
        }

        assert!(menus() < before + 10, "{before} -> {}", menus());
    }

    #[test]
    fn each_item_of_the_menu_does_what_it_says() {
        let item = |text: &str, action| Row::Item {
            text: text.into(),
            action,
            on: false,
            enabled: true,
        };
        let state = MenuState {
            file: true,
            playing: true,
            playable: true,
            video: true,
            previous: true,
            next: true,
            list: false,
            full_screen: false,
            on_top: false,
            speed: 1.0,
            repeat: Repeat::Off,
            tracks: vec![
                Row::Heading("Sound"),
                item("English & more", Action::Sound(0)),
                Row::Separator,
                Row::Heading("Subtitles"),
                item("Off", Action::Subtitle(None)),
            ],
            delay: 0.3,
            sound_delay: Some(-0.1),
            chapters: Arc::new(vec![Chapter {
                start: 65.0,
                name: "The bridge".into(),
            }]),
            chapter: Some(0),
            update: Some(("Update to 0.2.0".into(), true)),
            can_check: true,
            daily: true,
            open_with: false,
        };
        let mut items = Items(Vec::new());
        // SAFETY: the menu is destroyed below, and the buffer is writable.
        let (menu, text) = unsafe {
            let menu = CreatePopupMenu().unwrap();

            (menu, move |number: usize| {
                let mut text = [0; 64];
                let length = GetMenuStringW(menu, number as u32, Some(&mut text), MF_BYCOMMAND);

                String::from_utf16_lossy(&text[..length as usize])
            })
        };
        fill(&mut items, menu, &state).unwrap();

        // Also those of the submenus.
        for (words, does) in [
            ("Pause\tSpace", Chosen::Command(Command::TogglePlay)),
            ("1.25\u{d7}", Chosen::Command(Command::Speed(1.25))),
            (
                "The folder",
                Chosen::Command(Command::Repeat(Repeat::Folder)),
            ),
            ("The bridge\t01:05", Chosen::Chapter(0)),
            ("English && more", Chosen::Track(Action::Sound(0))),
            (
                "Later by 0.05 s\tShift+H",
                Chosen::Command(Command::ShiftSound(0.05)),
            ),
            (
                "Reset the delay of -0.10 s",
                Chosen::Command(Command::ShiftSound(0.1)),
            ),
            ("Off", Chosen::Track(Action::Subtitle(None))),
            (
                "Reset the delay of +0.3 s",
                Chosen::Command(Command::Shift(-0.3)),
            ),
            (
                "Save the picture\tCtrl+S",
                Chosen::Command(Command::SavePicture),
            ),
            ("Show in Explorer", Chosen::ShowInExplorer),
            ("Update to 0.2.0", Chosen::Update),
        ] {
            let at = items.0.iter().position(|one| *one == does).unwrap();
            assert_eq!(text(at + 1), words);
        }

        // SAFETY: made above.
        unsafe { DestroyMenu(menu).unwrap() };
    }
}
