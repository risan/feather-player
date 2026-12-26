//! What Wren asks of the Windows shell: the open dialog, dropped files, the right click menu and
//! showing a file in Explorer.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
use windows::Win32::UI::Shell::{
    DragFinish, DragQueryFileW, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FileOpenDialog, HDROP, IFileOpenDialog, SHOpenFolderAndSelectItems, SHParseDisplayName,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

use crate::input::Command;
use crate::layout::{SPEEDS, speed_text};
use crate::playlist::{MUSIC, VIDEO};
use crate::sys::Com;

/// The files that the user chose, or none when the dialog was cancelled.
pub fn choose_files(window: HWND) -> Vec<PathBuf> {
    let _com = Com::apartment();

    ask(window).unwrap_or_default()
}

fn ask(window: HWND) -> Result<Vec<PathBuf>> {
    let types: Vec<String> = VIDEO
        .iter()
        .chain(&MUSIC)
        .map(|extension| format!("*.{extension}"))
        .collect();
    let types = HSTRING::from(types.join(";"));
    let filters = [
        COMDLG_FILTERSPEC {
            pszName: w!("Video and music"),
            pszSpec: windows::core::PCWSTR(types.as_ptr()),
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
        dialog
            .SetOptions(options | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chosen {
    Command(Command),
    ShowInExplorer,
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
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
        append(menu, 5, "Files in this folder\tL", state.file, state.list)?;
        append(menu, 6, &format!("{full}\tF"), state.video, false)?;
        append(menu, 7, "Show in Explorer", state.file, false)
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
    let index = usize::try_from(chosen?).ok()?.checked_sub(1)?;

    Some(match commands().get(index)? {
        Some(command) => Chosen::Command(*command),
        None => Chosen::ShowInExplorer,
    })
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
