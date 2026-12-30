# How the controls behave
`design.html` shows the look: sizes, colours and glyphs come from there (CSS px = DIP). This file is part
of the contract for slice 2. Slice 3 adds what is marked (3); until then it is not drawn, because a
button that does nothing is worse than no button.

## Frame
- Feather draws its own title bar and keeps the Windows behaviour: resize edges, shadow, rounded corners,
  snap layouts on the maximize button, system menu (Alt Space, right click), double click to maximize.
- The bar shows the file name. The taskbar shows `name - Feather Player`.
- A fresh window is small (576 x 220 DIP), which a first music file keeps. A first video makes it fit
  the picture, at most 80 % of the work area. After the user sizes it, or a second file opens, Feather
  leaves the size alone. The smallest size is 360 x 200 DIP.

## Showing and hiding (video)
- Moving the mouse shows title bar, controls and cursor. They fade out after 2 s without movement.
- They stay while paused, while the mouse is over them, while dragging, while a menu is open, and while
  the keyboard focus is on a control. Leaving the window hides them at once when it plays.
- A keyboard command does not bring all controls back. A small label in the top left says what happened
  for 1 s, also over music when the window is too narrow for the volume bar: `Volume 70 %`, `Muted`, `+5 s  16:09`, `1.25x`, `Paused`, `Playing`. No label when the controls are visible
  and already show it.
- Fades take 150 ms, and none when Windows has animations off. No timer runs when nothing changes.
- Music and the empty window always show everything.

## Controls, from left to right
| Control | Mouse | Tooltip |
| --- | --- | --- |
| Seek bar | 24 DIP high target. Click jumps, drag follows with a jump at most every 100 ms and an exact one on release. Hover shows the time under the mouse and a lighter part. The knob shows on hover, drag and focus | |
| Play / pause | filled glyph, shows what the click will do | `Play  Space` |
| Previous, next | dimmed when there is nothing to go to: previous in the first 3 s of the first file, next on the last | `Next file  N` |
| Volume | click mutes, the glyph shows muted / low / high; bar drags; wheel anywhere is 5 %. The bar shows its number while it changes | `Mute  M`, `Volume 70 %  ↑ ↓` |
| Time | click changes between length and time left | `Show the time left` |
| Speed | menu: 0.5, 0.75, 1, 1.25, 1.5, 2 | `Speed  [ ]` |
| Tracks (3) | one menu with Sound and Subtitles; hidden when there is no choice | |
| Files | opens the list | `Files in this folder  L` |
| Full screen | not for music | `Full screen  F` |

- A menu never lies under the title bar: in a low window the speeds stand in two columns.
- After a file failed to open, play and speed are dimmed and Tab passes over them.
- Targets are 34 x 32 DIP or larger. Hover, pressed and focus look different. Tooltips after 500 ms.
- In a narrow window these go first, in this order: volume bar, speed, previous and next, length.
- On a file without a length the seek bar is dimmed and does nothing.
- The previous button goes to the start when more than 3 s have played, and to the file before otherwise.

## Picture
- Click: play or pause, at once. Double click: full screen, and the first click is undone.
- Dragging the picture moves the window. Right click opens a menu at the mouse with every command and its
  key: Open, Play, Previous, Next, Speed, Repeat, Chapters, Files, Full screen, Save the picture, Always on top, Show in Explorer, Keys. The subtitles
  submenu ends with `Earlier by 0.1 s`, `Later by 0.1 s` and, when they are moved, `Reset the delay of +0.3 s`.
  The sound submenu of a film ends the same way, in steps of 0.05 s.

## Keys
Space or K play, Left / Right 5 s, Ctrl Left / Right 60 s, Home start, End
5 s before the end, 0 to 9 that tenth of the file (without a modifier), Up / Down volume, M mute, F or
F11 or Alt Enter full screen, Esc closes a menu, then the list, then full screen, N or Page Down next, P or
Page Up previous, `[` `]` speed, Backspace normal speed, `,` `.` one picture back or on, which pauses a
video that plays, L list, R repeat (file, folder, off), Shift N and Shift P next and previous chapter, Shift G and Shift H the sound of a film earlier and later, Ctrl S save the picture, Ctrl T always on top, Ctrl O open, Ctrl W or Ctrl Q close, F1 or `?` the sheet of the keys, media keys of the keyboard. Tab and Shift
Tab move the focus with a visible ring; Space or Enter presses it; arrows move in menus, the list and
the bars. Without focus the arrows mean seek and volume.

The sheet of the keys lies over the window in the look of the menus, in three columns. Any key or click closes
it and does nothing else. The buttons of the title bar still work, and a right click opens its menu. A low window cuts its last rows, a narrow one its last columns.

## Files in the folder
- The files of the same folder that Feather can open, sorted like Explorer (`StrCmpLogicalW`). Only names:
  lengths would mean opening every file. Read on a thread, because a network folder can be slow.
- The list takes 250 DIP beside the picture. In full screen, or below 700 DIP, it lies over it.
- A music window has no picture to stand beside, and is too low to lie over. It grows 220 DIP for a
  list below the controls, and shrinks back when the list closes.
- Click plays, wheel scrolls, the playing file is marked and scrolled into view. A long name ends in `…`
  and shows whole in a tooltip.
- Repeat is off in a new window and is not remembered. `This file` starts it again. `The folder` goes on with the next file of
  the same kind, so videos too, and after the last comes the first.
- At the end, music goes on with the next music file. A video stops on its last picture and the play
  button starts it again. The last file stops. Changing the speed there keeps the picture.
- Only a normal end goes on: a file that was cut off, or whose sound failed, stays with its message. A
  file with a few damaged parts still goes on.
- The step at the end goes by the name of the file, so that nothing has to be opened to find it. An MKV
  or MP4 with only sound plays when it is chosen, and this step skips it.
- A file that is gone or broken shows its message, and next and previous still work. The message says
  in plain words what is wrong: damaged, not found, not allowed or a kind that Feather does not play.
- A folder without files that Feather plays, or one that cannot be read, is said in the top left for 4 s.
- Several dropped files play in Explorer order and are the list. A dropped folder opens its files.

## Music
- Cover, title, artist and album, format line. Without tags: the file name; without a cover: a plain
  tile with a note glyph. The cover is scaled once to its drawn size and the big one is freed.

## Empty window
- Open file, `Ctrl O`, `or drop it here`, in the middle of the window until there are recent files to
  stand below them. Recent files (3).
- While nothing has the focus, Enter opens the newest recent file, or asks for one when there is none, and Space
  asks for one.

## Updates
- Nothing shows while there is no newer version, and no dialog ever opens. A film whose controls are away
  is not disturbed: the button waits in the title bar until that shows.
- The button has the accent colour and stands left of the caption buttons. The file name is cut to make
  room. It says `Update to 0.2.0`, then `Updating 42 %` (dimmed), then `Restart to update`. Tab reaches it
  last.
- A restart opens the same file at the same place, also a short one, playing or paused as before, with
  the same speed. Full screen, the open list and the files that were dropped together are not kept.
  Without a restart, the next start is the new version. The old window closes only once the new one is up,
  and otherwise goes on and says `The new version could not be started`.
- A click does what the button or the menu showed when the mouse went down or the menu opened. If that has
  changed since, it does nothing.
- A failure is said in the top left while the controls show, and the button says `Try update again`. In a
  folder that cannot be written it says `Download 0.2.0` and opens the download page in the browser.
- The tooltip of the button says what a click does: `Installs while you go on`, `Starts the new version at the
  same place` or `Opens the download page`.
- The right click menu ends with the version of Feather, what the button does, `Check for updates`, and
  `Check for updates daily` with a check mark, which is remembered and is the same in every open window.
- A check from the menu says `Looking for updates…` in the top left at once, and then always answers there:
  `Feather Player 0.1.0 is up to date`, `Feather Player 0.2.0 is available`, `Restart to update to 0.2.0`,
  `Could not reach GitHub` or `Could not read the latest release`. After a failed update it brings back
  `Update to 0.2.0`.
- The daily check comes 5 s after the start, at most once a day over all windows, also after one that
  failed. A window that stays open looks every hour whether a day has passed.

## Windows
- The media controls of Windows show the title (or the name of the file), the artist, the album and the cover, and whether it
  plays. Their buttons do what those of the window do. A file that cannot be played and the empty window are not there.
- One press of a media key can come both to the window and through these controls. The second within half a second is dropped.
- A screen reader gets each control with the name of its tooltip, its key, its value and what it can do, the open menu, the list
  and the sheet of the keys. It hears where the focus goes, and every label that has no control of its own.
- Always on top is for this window alone and is not remembered. Windows gives it only to a window that is in front: the
  label says what is true after.
- `Offer Feather in "Open with"` writes to the registry of this user, and nothing else does. It has a check mark while the
  entry opens this very program. It never makes Feather the default: Windows lets only the user do that.

## Limits
- AC3 and AC4 stay true with all of this: 20 MB empty and with music, also with a cover, 200 ms to start.
- Changing speed keeps the pitch. What it needs is loaded only when the speed is not 1.
- A minimized window draws nothing. A video in it lets the screen go off, but not the PC to sleep.
- Playing without visible controls costs no more than before. The controls never delay a picture: AC2
  holds while they fade and while the list scrolls.
- All text and glyphs come from fonts of Windows. Segoe Fluent Icons is missing on Windows 10: use Segoe
  MDL2 Assets there, with outlines where it has no filled glyph.
