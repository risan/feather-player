//! What Feather asks of the Windows shell: the open dialog, dropped files, the right click menu and
//! showing a file in Explorer.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
use windows::Win32::UI::Shell::{
    DragFinish, DragQueryFileW, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FileOpenDialog, HDROP, IFileOpenDialog, SHOpenFolderAndSelectItems,
    SHParseDisplayName, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::input::Command;
use crate::layout::{Action, Row, SPEEDS, speed_text};
use crate::playlist::{MUSIC, VIDEO};
use crate::sys::Com;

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
    pub speed: f64,
    /// The rows of the tracks menu.
    pub tracks: Vec<Row>,
    /// The words of the update button, and whether it can be pressed.
    pub update: Option<(String, bool)>,
    /// No check for updates is under way.
    pub can_check: bool,
    pub daily: bool,
}

/// What the items of the menu do, by their number less one. None is "Show in Explorer".
fn commands() -> Vec<Option<Command>> {
    let mut commands = vec![
        Some(Command::Open),
        Some(Command::TogglePlay),
        Some(Command::Previous),
        Some(Command::Next),
        Some(Command::List),
        Some(Command::FullScreen),
        None,
    ];
    commands.extend(SPEEDS.map(|speed| Some(Command::Speed(speed))));

    commands
}

/// The number of the first track in the right click menu: it and the next ones are rows of
/// `MenuState::tracks`.
const TRACK: usize = 100;
/// The numbers of the items about updates.
const UPDATE: usize = 50;
const CHECK: usize = 51;
const DAILY: usize = 52;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chosen {
    Command(Command),
    Track(Action),
    ShowInExplorer,
    /// What the update button does.
    Update,
    CheckForUpdates,
    CheckDaily,
}

fn append(menu: HMENU, id: usize, text: &str, enabled: bool, checked: bool) -> Result<()> {
    let mut flags = MF_STRING;

    if !enabled {
        flags |= MF_GRAYED;
    }

    if checked {
        flags |= MF_CHECKED;
    }

    // SAFETY: the menu is live and the text is copied.
    unsafe { AppendMenuW(menu, flags, id, &HSTRING::from(text)) }
}

/// Adds the submenu of the speeds, which belongs to `menu` once it is there, and until then to
/// this function.
fn append_speeds(menu: HMENU, state: &MenuState) -> Result<()> {
    // SAFETY: both menus are live, and the submenu is destroyed when `menu` does not take it.
    unsafe {
        let speeds = CreatePopupMenu()?;
        let added = SPEEDS
            .into_iter()
            .enumerate()
            .try_for_each(|(index, speed)| {
                let checked = speed == state.speed;
                append(
                    speeds,
                    8 + index,
                    &speed_text(speed),
                    state.playable,
                    checked,
                )
            })
            .and_then(|()| AppendMenuW(menu, MF_POPUP, speeds.0 as usize, w!("Speed\t[ ]")));

        if added.is_err() {
            DestroyMenu(speeds).ok();
        }

        added
    }
}

/// Adds one submenu for the sound tracks and one for the subtitles, when the file has them.
fn append_tracks(menu: HMENU, state: &MenuState) -> Result<()> {
    let mut title = None;
    let mut items: Vec<(usize, &str, bool, bool)> = Vec::new();
    let end = Row::Separator;

    // A separator ends each group of rows, so one more ends the last.
    for (index, row) in state.tracks.iter().chain([&end]).enumerate() {
        match row {
            Row::Heading(name) => title = Some(*name),
            Row::Item {
                text, on, enabled, ..
            } => items.push((TRACK + index, text, *enabled, *on)),
            Row::Separator => {
                let Some(title) = title.take() else {
                    continue;
                };
                let key = if title == "Sound" { "A" } else { "S" };
                let label = HSTRING::from(format!("{title}\t{key}"));

                // SAFETY: both menus are live, and the submenu is destroyed when `menu` does not
                // take it.
                unsafe {
                    let submenu = CreatePopupMenu()?;
                    let added = items
                        .drain(..)
                        .try_for_each(|(id, text, enabled, on)| {
                            append(submenu, id, text, enabled, on)
                        })
                        .and_then(|()| AppendMenuW(menu, MF_POPUP, submenu.0 as usize, &label));

                    if added.is_err() {
                        DestroyMenu(submenu).ok();
                        return added;
                    }
                }
            }
        }
    }

    Ok(())
}

fn fill(menu: HMENU, state: &MenuState) -> Result<()> {
    let play = if state.playing { "Pause" } else { "Play" };
    let full = if state.full_screen {
        "Leave full screen"
    } else {
        "Full screen"
    };

    // SAFETY: the menus are live. The submenu belongs to the menu once it is appended.
    unsafe {
        append(menu, 1, "Open\u{2026}\tCtrl+O", true, false)?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
        append(menu, 2, &format!("{play}\tSpace"), state.playable, false)?;
        append(menu, 3, "Previous\tP", state.previous, false)?;
        append(menu, 4, "Next\tN", state.next, false)?;
        append_speeds(menu, state)?;
        append_tracks(menu, state)?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
        append(menu, 5, "Files in this folder\tL", state.file, state.list)?;
        append(menu, 6, &format!("{full}\tF"), state.video, false)?;
        append(menu, 7, "Show in Explorer", state.file, false)?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;

        if let Some((words, usable)) = &state.update {
            append(menu, UPDATE, words, *usable, false)?;
        }

        append(menu, CHECK, "Check for updates", state.can_check, false)?;
        append(menu, DAILY, "Check for updates daily", true, state.daily)
    }
}

/// Shows the menu at a point of the screen, and waits until it is closed.
pub fn context_menu(window: HWND, x: i32, y: i32, state: &MenuState) -> Option<Chosen> {
    // SAFETY: the menu is destroyed below, with its submenu.
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    let filled = fill(menu, state);
    // SAFETY: the window is live. With TPM_RETURNCMD the number of the chosen item is returned.
    let chosen = unsafe {
        let chosen = filled.ok().map(|()| {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                x,
                y,
                None,
                window,
                None,
            )
            .0
        });
        DestroyMenu(menu).ok();

        chosen
    };
    let id = usize::try_from(chosen?).ok()?;

    if id >= TRACK {
        return match state.tracks.get(id - TRACK)? {
            Row::Item { action, .. } => Some(Chosen::Track(*action)),
            _ => None,
        };
    }

    Some(match id {
        UPDATE => Chosen::Update,
        CHECK => Chosen::CheckForUpdates,
        DAILY => Chosen::CheckDaily,
        _ => match commands().get(id.checked_sub(1)?)? {
            Some(command) => Chosen::Command(*command),
            None => Chosen::ShowInExplorer,
        },
    })
}

/// What the right click menu of a recent file does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecentChoice {
    Remove,
    Clear,
}

pub fn recent_menu(window: HWND, x: i32, y: i32) -> Option<RecentChoice> {
    // SAFETY: the menu is destroyed below. The window is live, and with TPM_RETURNCMD the number of
    // the chosen item is returned.
    let chosen = unsafe {
        let menu = CreatePopupMenu().ok()?;
        let filled = append(menu, 1, "Remove from the list", true, false)
            .and_then(|()| append(menu, 2, "Clear the list", true, false));
        let chosen = filled.ok().map(|()| {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                x,
                y,
                None,
                window,
                None,
            )
            .0
        });
        DestroyMenu(menu).ok();

        chosen
    };

    match chosen? {
        1 => Some(RecentChoice::Remove),
        2 => Some(RecentChoice::Clear),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Threading::{GR_USEROBJECTS, GetCurrentProcess, GetGuiResources};

    use super::*;

    #[test]
    fn a_submenu_that_cannot_be_added_is_not_left_behind() {
        let state = MenuState {
            file: true,
            playing: true,
            playable: true,
            video: true,
            previous: true,
            next: true,
            list: false,
            full_screen: false,
            speed: 1.0,
            tracks: Vec::new(),
            update: None,
            can_check: true,
            daily: true,
        };
        // SAFETY: a plain query of this process.
        let menus = || unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) };
        // Loads what menus need.
        assert!(append_speeds(HMENU::default(), &state).is_err());
        let before = menus();

        for _ in 0..100 {
            assert!(append_speeds(HMENU::default(), &state).is_err());
        }

        assert!(menus() < before + 10, "{before} -> {}", menus());
    }
}
