# Subtitles, tracks and memory of files (slice 3)
Part of the contract for slice 3, together with the items marked (3) in `controls.md` and `design.html`.

## Tracks menu
- One button (CC glyph, `Sound and subtitles  T`) opens one menu: Sound, then Subtitles with `Off`, each
  track, and `Open a file…`. The Sound part shows only with two tracks or more. For music the button
  shows only when there are two sound tracks.
- A track is named by its language and title: `English`, `English, Commentary`, `Track 3` without either.
  Two equal names get their format or channels: `English 5.1`.
- A long menu scrolls. It follows the rules of the speed menu: keyboard, never under the title bar.
- Changing the sound track goes on at the same place, with a break of less than a second.
- Keys: T menu, S next subtitle (`Off` included), A next sound track. The label names the new one. The
  right click menu has Sound and Subtitles too.

## Subtitles
- Text: SRT, ASS/SSA (as plain text), WebVTT and mov_text, inside the file or beside it.
- Pictures: PGS, DVD and DVB, inside the file only. Other kinds are listed dimmed as `not supported`.
  Only the track that is on is read and decoded, and at most 4 MB of it is kept, as numbers of a palette. The
  graphics card holds the one that shows. Choosing one reads the file again from the key picture before.
- A picture shows where its file wants it. Its screen can be higher or wider than a film that was cut, so
  parts at the bottom move up into the window, and above the controls while these show.
- A file beside the video with the same name, or the same name plus a language (`Film.en.srt`), is found
  and listed. Dropping a subtitle file on a playing video loads it.
- What is on at the start: the track that the user chose last for this file, or else one with the forced
  or default flag, or else a file beside the video, or else off.
- Text files are UTF-8, UTF-16 with a mark, or the PC's own code page when the text is not valid UTF-8.
- Look: Segoe UI semibold, white with a dark outline, centred, 4.5 % of the picture's height and at least
  16 DIP, at most 80 % of the picture's width. Line breaks and italics stay; other tags and ASS drawings
  go. Overlapping lines stack. The text lies above the controls while they show, and comes down again.
- Keys G and H move the subtitles 0.1 s earlier and later; the label says `Subtitles +0.3 s`. The
  offset belongs to this file until it is closed.
- A cue that began before the key picture where a seek lands can be missing. The same holds for the
  first seconds after a seek while H shows the subtitles later than the file says.
- A track that cannot be read or decoded leaves the one before it on. At the start, the next file in
  line is tried. A track is remembered once it plays or was read, and one of pictures once its decoder is open:
  damaged pictures in it are left out, as damaged lines of text are.
- Subtitle text and files are untrusted: a file over 10 MB is refused with a message, long lines and
  lines without end are bounded, and nothing in them can open another file. A file with more cues than
  fit (20,000 or 4 MB) shows its first ones.

## Sound that is moved
- Shift G and Shift H play the sound of a film 0.05 s earlier and later, up to 2 s; the label says
  `Sound +0.05 s`. It stays for all films until the window closes, because it belongs to the speakers.
  Music has no such shift.

## Chapters
- Gaps in the seek bar mark them, at least 6 DIP apart. The time under the mouse has the chapter's name.
- Shift N goes to the next one. Shift P goes to the start of this one, or in its first 3 s to the one before.
  The right click menu lists them when there are two or more.

## Saved pictures
- Ctrl S saves the picture that shows as `Pictures\Feather Player\<film> 0-12-34.png`: in the size and shape
  of the film, without subtitles and controls. Nothing is overwritten. With `FEATHER_DATA` set, it goes
  to `Pictures` in that folder.

## What Feather remembers
- Volume, mute, window size and place, and per file: position, sound and subtitle track. Speed always
  starts at 1. A place that is not on any screen now is ignored.
- The size is kept only when the user gave it, by dragging an edge. A window that fitted itself to a
  video is not kept at that size: it fits the next one anew. Maximized is kept.
- One file in `%LOCALAPPDATA%\Feather Player\`, written on a thread, first to a temporary file and then renamed. A
  damaged file means a fresh start, never a message or a crash. Two open windows do not lose each
  other's files: read again before writing. A file that is there and cannot be read is left as it is,
  and the write is tried again.
- The newest 50 files. A position is kept for files of 5 minutes or longer, after the first 30 s, and
  is forgotten in the last 5 % or last 60 s, whichever is shorter.
- Opening such a file goes on where it stopped, and the label says `Resumed at 16:04  Home: from start`
  for 4 s.
- The empty window lists the newest files that fit, with `16:04 of 42:18` or the length. Click or Enter
  opens. A right click offers `Remove from the list` and `Clear the list`. Files that are gone stay until
  they are clicked; then the message says so and the row goes. Nothing looks for them on the window
  thread or at the start.
- The self-test and `scripts/drive.ps1` never read or write the user's own file: they use a folder of
  their own.

## Playback problems to fix
- A picture that its file marks as turned (phones: 90, 180, 270 degrees) is shown upright, and the first
  window size follows. Mirrored ones may stay as they are.
- Interlaced video on the graphics card is deinterlaced by the video processor.
- A jump of the timestamps of sound and picture together by more than 10 s, forwards or back, plays on
  without silence, and the shown time goes on. A jump forward shortens the shown length by the gap.
  After a jump back the length is not known, and the seek bar does nothing. A seek passes a jump
  forward that was played since the file was opened; one that was not reached yet is not known.
- A decoder that is slower than real time skips pictures to stay with the sound.

## Limits
- AC2, AC3 and AC4 as before. AC3 with a full list of 50 files.
- Accepted: music right after a video is over the limit for about 10 s, until the driver lets go.
