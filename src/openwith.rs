//! The entry of Feather in the "Open with" menu of Explorer, and in the default apps of Windows. It is
//! made only when the user asks for it, for this user alone, and can be taken away again.

use std::path::Path;

use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows_registry::{CURRENT_USER, Key, Result};

use crate::playlist::{MUSIC, VIDEO};

/// The two kinds of files, as Windows knows them, with the name that Explorer shows for one that
/// Feather is the default for.
const KINDS: [(&str, &str, &[&str]); 2] = [
    ("FeatherPlayer.Video", "Video file", &VIDEO),
    ("FeatherPlayer.Music", "Music file", &MUSIC),
];
const NAME: &str = "Feather Player";
const APPS: &str = r"Software\RegisteredApplications";
const OWN: &str = r"Software\Feather Player";
const CAPABILITIES: &str = r"Software\Feather Player\Capabilities";

fn command(program: &Path) -> String {
    format!("\"{}\" \"%1\"", program.display())
}

/// Whether the entry is there and opens this program, and not a copy that was moved away.
fn has(user: &Key, program: &Path) -> bool {
    let known = |(kind, _, _): &(&str, _, _)| {
        user.open(format!(r"Software\Classes\{kind}\shell\open\command"))
            .and_then(|key| key.get_string(""))
            .is_ok_and(|known| known == command(program))
    };

    KINDS.iter().all(known)
}

fn add(user: &Key, program: &Path) -> Result<()> {
    let capabilities = user.create(CAPABILITIES)?;
    capabilities.set_string("ApplicationName", NAME)?;
    capabilities.set_string(
        "ApplicationDescription",
        "Plays videos and music with little memory",
    )?;
    let types = capabilities.create("FileAssociations")?;

    for (kind, name, extensions) in KINDS {
        let class = user.create(format!(r"Software\Classes\{kind}"))?;
        class.set_string("", name)?;
        class
            .create("DefaultIcon")?
            .set_string("", format!("\"{}\",0", program.display()))?;

        for extension in extensions {
            user.create(format!(r"Software\Classes\.{extension}\OpenWithProgids"))?
                .set_string(kind, "")?;
            types.set_string(format!(".{extension}"), kind)?;
        }

        // Last, because it says that the entry is whole.
        class
            .create(r"shell\open\command")?
            .set_string("", command(program))?;
    }

    user.create(APPS)?.set_string(NAME, CAPABILITIES)
}

/// Takes away what `add` made, and nothing else. What is gone already is no failure.
fn remove(user: &Key) {
    if let Ok(apps) = user.options().read().write().open(APPS) {
        apps.remove_value(NAME).ok();
    }

    user.remove_tree(OWN).ok();

    for (kind, _, extensions) in KINDS {
        user.remove_tree(format!(r"Software\Classes\{kind}")).ok();

        for extension in extensions {
            let path = format!(r"Software\Classes\.{extension}\OpenWithProgids");

            if let Ok(list) = user.options().read().write().open(path) {
                list.remove_value(kind).ok();
            }
        }
    }
}

/// Explorer reads its menus again.
fn tell_explorer() {
    // SAFETY: this event has no parameters.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

pub fn is_on() -> bool {
    std::env::current_exe().is_ok_and(|program| has(CURRENT_USER, &program))
}

/// Adds the entry or takes it away, and returns whether that worked.
pub fn set(on: bool) -> bool {
    let done = if on {
        std::env::current_exe().is_ok_and(|program| add(CURRENT_USER, &program).is_ok())
    } else {
        remove(CURRENT_USER);
        !is_on()
    };
    tell_explorer();

    done
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::{HKEY, KEY_ALL_ACCESS, RegLoadAppKeyW};
    use windows::core::HSTRING;

    use super::*;

    /// A registry of its own in a file, so that the test never touches the one of the user.
    fn registry(folder: &Path) -> Key {
        let file = HSTRING::from(folder.join("user.dat").as_os_str());
        let mut key = HKEY::default();

        // SAFETY: the key is only this one's, which closes it.
        unsafe {
            RegLoadAppKeyW(&file, &mut key, KEY_ALL_ACCESS.0, 0, None)
                .ok()
                .unwrap();
            Key::from_raw(key.0)
        }
    }

    #[test]
    fn the_entry_opens_this_program_and_leaves_nothing_of_its_own_behind() {
        let folder = std::env::temp_dir().join(format!("feather-registry-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let user = registry(&folder);
        let program = Path::new(r"C:\Apps\Fünf Federn\feather-player.exe");
        // Another player is there already.
        let other = r"Software\Classes\.mp4\OpenWithProgids";
        user.create(other)
            .unwrap()
            .set_string("Other.mp4", "")
            .unwrap();
        user.create(APPS).unwrap().set_string("Other", "x").unwrap();
        assert!(!has(&user, program));

        add(&user, program).unwrap();

        assert!(has(&user, program));
        assert!(
            !has(&user, Path::new(r"D:\feather-player.exe")),
            "it was moved"
        );
        let opens = user.open(r"Software\Classes\FeatherPlayer.Video\shell\open\command");
        assert_eq!(
            opens.unwrap().get_string("").unwrap(),
            r#""C:\Apps\Fünf Federn\feather-player.exe" "%1""#
        );
        let listed = |extension: &str| {
            let path = format!(r"Software\Classes\.{extension}\OpenWithProgids");
            let key = user.open(path).unwrap();
            let names = key.values().unwrap().map(|(name, _)| name);

            names.collect::<Vec<String>>()
        };
        assert_eq!(listed("mp4"), ["Other.mp4", "FeatherPlayer.Video"]);
        assert_eq!(listed("flac"), ["FeatherPlayer.Music"]);
        // The path that Windows follows from the list of apps to the types of files.
        let found = user.open(APPS).unwrap().get_string(NAME).unwrap();
        let types = user.open(format!(r"{found}\FileAssociations")).unwrap();
        assert_eq!(types.get_string(".mkv").unwrap(), "FeatherPlayer.Video");

        remove(&user);

        assert!(!has(&user, program));
        assert_eq!(listed("mp4"), ["Other.mp4"]);
        assert!(listed("flac").is_empty());
        assert!(user.open(r"Software\Classes\FeatherPlayer.Music").is_err());
        assert!(user.open(OWN).is_err());
        let apps = user.open(APPS).unwrap();
        assert_eq!(apps.values().unwrap().count(), 1, "that of the other stays");

        drop((apps, types, user));
        std::fs::remove_dir_all(&folder).ok();
    }
}
