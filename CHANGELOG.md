# Changelog

## 0.5.2

Fixed:
- On a DVD whose film has half the size of a television screen, the picture subtitles were twice too wide and cut off.

## 0.5.1

Fixed:
- After a jump, an old television subtitle (DVB) could stay on the picture, or the right one could be missing.
- In a film with very many text subtitles, one that shows for a long time could keep new ones out.
- With moved sound, a film that was cut off could count as complete.
- A picture subtitle at the top no longer covers the title bar.

## 0.5.0

New:
- **Picture subtitles** of Blu-rays (PGS), DVDs and television (DVB) show. They are listed with the other subtitles.
- **Chapters** are marked on the seek bar, which also says their names. **Shift+N** and **Shift+P** go to the next and the previous one, and the right click menu lists them.
- **Sound that comes too soon or too late** in a film, as with some wireless headphones: **Shift+G** and **Shift+H** move it by 0.05 seconds. It stays that way for all films until you close the window.
- **Save the picture** that shows with **Ctrl+S**. It goes to `Pictures\Feather Player` as a PNG file, in the size of the film and without the subtitles.

## 0.4.1

Better:
- Playing a link can take a few megabytes less memory.

## 0.4.0

New:
- **Links.** Copy the address of a video or music file on the web and press **Ctrl+V**. It plays while it comes in, and jumps to any place if the server allows it.
- **Plugins.** A small program of your own can teach Feather Player the links of a web site. See [docs/plugins.md](docs/plugins.md).

Better:
- Less memory after a jump: at most about 50 MB instead of 114 MB for 1080p, and 135 MB instead of 279 MB for 4K.
- Faster jumps in most videos: a jump in 4K takes about 190 ms instead of 280.

## 0.3.0

New:
- **Media controls of Windows.** The panel that comes with the volume keys shows the title, the artist and the cover. Its buttons and the media keys work while another program is in front.
- **Screen readers** read every control, menu and file, and hear what changes.
- **Always on top** with **Ctrl+T** or in the right click menu.
- **Repeat** the file or the folder with **R** or in the right click menu.
- **"Open with"**: the right click menu can add Feather Player to that menu of Explorer, and take it away again.

## 0.2.0

New:
- **F1** shows what the keys do.
- The volume shows its number while it changes.
- The right click menu moves subtitles earlier and later, and shows the version.
- New keys: **0** to **9** and **End** for a place in the file, **Ctrl+W** to close, and **Enter** and **Space** in the empty window.
- **,** and **.** also work while a video plays: they pause it first.
- A new icon.

Better:
- Much less work for the processor while the mouse moves, while music plays and while the window is minimized.
- A minimized video lets the screen turn off.
- `Check for updates` always answers, also after an update that failed.
- FFmpeg, dav1d, zlib and liblzma are the newest versions.

Fixed:
- A label could stay on the picture after a turn of the wheel.
- Long messages ran out of the window.
- Sound could start late when a video was opened.

## 0.1.0

The first release: video and music, subtitles, sound tracks, the files of the folder, and updates with one click.
