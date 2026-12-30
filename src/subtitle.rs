//! Text subtitles: SRT, ASS/SSA and WebVTT, from a file or from the packets of one, and mov_text.
//! Picture subtitles come decoded, and are kept here too.
//! All of it is untrusted. Only text and italics come out, and every length has a bound.

use std::borrow::Cow;
use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use windows::Win32::Globalization::{CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};

/// A larger subtitle file is refused.
const FILE_LIMIT: u64 = 10 * 1024 * 1024;
const TOO_LARGE: &str = "This subtitle file is too large (over 10 MB)";
const UNREADABLE: &str = "Feather Player cannot read this subtitle file";
const NOTHING: &str = "There are no subtitles in this file";
/// Of one cue.
const LINES: usize = 8;
const LINE_CHARS: usize = 200;
/// Of one line of a file.
const LINE_BYTES: usize = 4000;
/// A tag of SRT or WebVTT is not longer than this, and an override block of ASS not longer than a
/// line. What does not close by then is text, so that a line of nothing but openings is not searched
/// to its end from each of them.
const TAG_BYTES: usize = 200;
/// Of one track. A file with more keeps its first cues.
const CUES: usize = 20_000;
pub const BYTES: usize = 4 * 1024 * 1024;
/// Cues that start at the same moment. Each new one is compared with all of them.
const SAME_START: usize = 32;
/// Cues that are on the screen together.
const STACK: usize = 4;

/// What one cue says, with its line breaks.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    /// The parts in italics, counted in UTF-16 units, as DirectWrite counts.
    pub italic: Vec<Range<u32>>,
    /// What a picture subtitle shows instead of text.
    pub image: Option<Image>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    /// The size of the screen that the parts have their places on.
    pub screen: (u32, u32),
    pub parts: Vec<ImagePart>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ImagePart {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// A number of `colours` for each pixel, which takes a quarter of the memory of its colour.
    pub pixels: Vec<u8>,
    /// Blue, green, red and alpha, the first three already times the alpha. 256 of them.
    pub colours: Vec<[u8; 4]>,
}

/// Whether FFmpeg's codec of this name makes pictures.
pub fn is_picture(codec: &str) -> bool {
    ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle"].contains(&codec)
}

#[derive(Clone, Debug)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: Arc<Text>,
}

/// Puts a `Text` together, within its bounds.
#[derive(Default)]
struct Builder {
    text: String,
    italic: Vec<Range<u32>>,
    since: Option<u32>,
    units: u32,
    lines: usize,
    line_chars: usize,
}

impl Builder {
    fn push(&mut self, character: char) {
        let character = match character {
            '\n' => '\n',
            '\t' => ' ',
            character if character.is_control() => return,
            character => character,
        };

        // Nothing starts with space or an empty line.
        if self.text.is_empty() && character.is_whitespace() {
            return;
        }

        if character == '\n' {
            self.lines += 1;
            self.line_chars = 0;
        } else {
            self.line_chars += 1;
        }

        if self.lines < LINES && self.line_chars <= LINE_CHARS {
            self.text.push(character);
            self.units += character.len_utf16() as u32;
        }
    }

    fn italic(&mut self, on: bool) {
        match (self.since, on) {
            (None, true) => self.since = Some(self.units),
            (Some(since), false) => {
                self.since = None;

                if since < self.units {
                    self.italic.push(since..self.units);
                }
            }
            _ => {}
        }
    }

    /// None when nothing is left to show.
    fn finish(mut self) -> Option<Text> {
        self.italic(false);
        let length = self.text.trim_end().len();
        let dropped: u32 = self.text[length..]
            .chars()
            .map(|c| c.len_utf16() as u32)
            .sum();
        self.text.truncate(length);
        let units = self.units - dropped;

        for range in &mut self.italic {
            range.end = range.end.min(units);
        }

        self.italic.retain(|range| range.start < range.end);

        (!self.text.is_empty()).then_some(Text {
            text: self.text,
            italic: self.italic,
            image: None,
        })
    }
}

/// What `text` holds up to `close`, and what follows that, when it closes within `limit` bytes.
fn enclosed(text: &str, close: char, limit: usize) -> Option<(&str, &str)> {
    let end = prefix(text, limit).find(close)?;

    Some((&text[..end], &text[end + 1..]))
}

/// A line of SRT or WebVTT: its tags go, and italics stay. `entities` are those of WebVTT.
fn markup(builder: &mut Builder, line: &str, entities: bool) {
    let mut rest = line;

    while let Some(first) = rest.chars().next() {
        if first == '<'
            && let Some((tag, after)) = enclosed(&rest[1..], '>', TAG_BYTES)
        {
            let name = tag
                .strip_prefix('/')
                .unwrap_or(tag)
                .split([' ', '.', '\t'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let time = name.starts_with(|c: char| c.is_ascii_digit()) && name.contains(':');

            if time
                || ["i", "b", "u", "s", "font", "c", "v", "lang", "ruby", "rt"]
                    .contains(&name.as_str())
            {
                if name == "i" {
                    builder.italic(!tag.starts_with('/'));
                }

                rest = after;
                continue;
            }
        }

        // ASS overrides, which many SRT files carry.
        if rest.starts_with("{\\")
            && let Some((_, after)) = enclosed(rest, '}', TAG_BYTES)
        {
            rest = after;
            continue;
        }

        if entities && first == '&' {
            let known = [
                ("&amp;", '&'),
                ("&lt;", '<'),
                ("&gt;", '>'),
                ("&nbsp;", '\u{a0}'),
                ("&lrm;", '\u{200e}'),
                ("&rlm;", '\u{200f}'),
            ];

            if let Some((name, character)) = known.iter().find(|(name, _)| rest.starts_with(name)) {
                builder.push(*character);
                rest = &rest[name.len()..];
                continue;
            }
        }

        builder.push(first);
        rest = &rest[first.len_utf8()..];
    }
}

/// The text of an ASS or SSA event, as plain text: override blocks go, apart from italics, and so
/// does what they draw.
fn ass_text(text: &str) -> Option<Text> {
    let mut builder = Builder::default();
    let mut rest = text;
    let mut drawing = false;

    while let Some(first) = rest.chars().next() {
        if first == '{'
            && let Some((block, after)) = enclosed(&rest[1..], '}', LINE_BYTES)
        {
            for tag in block.split('\\') {
                match tag.trim_end() {
                    "i1" => builder.italic(true),
                    "i0" | "i" => builder.italic(false),
                    // Back to the style, of which Feather knows only that it is upright.
                    tag if tag.starts_with('r') => {
                        builder.italic(false);
                        drawing = false;
                    }
                    tag => {
                        if let Some(Ok(scale)) = tag.strip_prefix('p').map(str::parse::<u32>) {
                            drawing = scale > 0;
                        }
                    }
                }
            }

            rest = after;
            continue;
        }

        let mut length = first.len_utf8();
        let character = match rest.as_bytes() {
            [b'\\', b'N', ..] => Some('\n'),
            [b'\\', b'n', ..] => Some(' '),
            [b'\\', b'h', ..] => Some('\u{a0}'),
            _ => None,
        };

        if character.is_some() {
            length = 2;
        }

        if !drawing {
            builder.push(character.unwrap_or(first));
        }

        rest = &rest[length..];
    }

    builder.finish()
}

fn lines_text<'a>(lines: impl Iterator<Item = &'a str>, entities: bool) -> Option<Text> {
    let mut builder = Builder::default();

    for line in lines {
        markup(&mut builder, line, entities);
        builder.push('\n');
    }

    builder.finish()
}

/// A file of an old Mac ends its lines with CR alone. `str::lines` knows the other ends.
fn line_breaks(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let alone = |at: usize| bytes[at] == b'\r' && bytes.get(at + 1) != Some(&b'\n');

    if (0..bytes.len()).any(alone) {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

/// The text of one packet of a subtitle stream, by the name FFmpeg has for its codec.
pub fn packet(codec: &str, data: &[u8]) -> Option<Text> {
    if codec == "mov_text" {
        return mov_text(data);
    }

    let text = String::from_utf8_lossy(&data[..data.len().min(LINES * LINE_BYTES)]);
    let text = line_breaks(text.trim_end_matches('\0'));

    match codec {
        // ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV, Effect, Text.
        "ass" | "ssa" => ass_text(text.splitn(9, ',').nth(8)?),
        "webvtt" => lines_text(text.lines(), true),
        _ => lines_text(text.lines(), false),
    }
}

/// The text of MP4: its length, the text, then boxes, of which "styl" says what is in italics.
fn mov_text(data: &[u8]) -> Option<Text> {
    let number = |bytes: &[u8]| {
        bytes
            .iter()
            .fold(0_usize, |all, byte| all << 8 | usize::from(*byte))
    };
    let length = number(data.get(..2)?);
    let text = data.get(2..2 + length)?;
    let mut italic: Vec<Range<usize>> = Vec::new();
    let mut boxes = &data[2 + length..];

    while boxes.len() >= 8 {
        let size = number(&boxes[..4]);
        let Some(content) = boxes.get(8..size) else {
            break;
        };

        if &boxes[4..8] == b"styl" && content.len() >= 2 {
            // Each style: first and last character, font, face, size and colour.
            for style in content[2..]
                .as_chunks::<12>()
                .0
                .iter()
                .take(number(&content[..2]).min(100))
            {
                if style[6] & 2 != 0 {
                    italic.push(number(&style[..2])..number(&style[2..4]));
                }
            }
        }

        boxes = &boxes[size..];
    }

    let mut builder = Builder::default();
    // UTF-8, or UTF-16 when it starts with a mark.
    let text = match text {
        [0xfe, 0xff, ..] | [0xff, 0xfe, ..] | [0xef, 0xbb, 0xbf, ..] => decode(text, CP_ACP),
        text => String::from_utf8_lossy(text),
    };
    let mut characters = text.chars().take(LINES * LINE_CHARS).enumerate().peekable();

    while let Some((index, character)) = characters.next() {
        // The styles count characters, so a CR that stands alone becomes the line break in place.
        let alone = character == '\r' && characters.peek().is_none_or(|(_, next)| *next != '\n');
        builder.italic(italic.iter().any(|range| range.contains(&index)));
        builder.push(if alone { '\n' } else { character });
    }

    builder.finish()
}

/// Seconds of a time such as "00:01:02,500", "01:02.500" or "0:00:01.00".
fn time(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    let (seconds, before) = parts.split_last()?;
    let digits = |part: &str| {
        !part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit())
    };
    let (whole, part) = seconds.split_once([',', '.']).unwrap_or((seconds, "0"));

    if before.is_empty() || before.len() > 2 || !digits(whole) || !digits(part) {
        return None;
    }

    let mut total = 0.0;

    for part in before.iter().chain([&whole]) {
        if !digits(part) {
            return None;
        }

        total = total * 60.0 + part.parse::<f64>().ok()?;
    }

    Some(total + part.parse::<f64>().ok()? / 10_f64.powi(part.len() as i32))
}

/// The line that says when a cue of SRT or WebVTT starts and ends.
fn timing(line: &str) -> Option<(f64, f64)> {
    let (start, end) = line.split_once("-->")?;

    Some((time(start)?, time(end.split_whitespace().next()?)?))
}

/// The start of a text, of at most `limit` bytes.
fn prefix(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);

    while !text.is_char_boundary(end) {
        end -= 1;
    }

    &text[..end]
}

/// A line of a file, without what is over its bound.
fn bounded(line: &str) -> &str {
    prefix(line, LINE_BYTES)
}

/// SRT and WebVTT: a line with the times, then the text up to an empty line.
fn srt(text: &str, entities: bool, cues: &mut Cues) {
    let mut lines = text.lines().map(bounded).peekable();

    while let Some(line) = lines.next() {
        let Some((start, end)) = timing(line) else {
            continue;
        };
        let mut said: Vec<&str> = Vec::new();

        while let Some(line) =
            lines.next_if(|line| !line.trim().is_empty() && timing(line).is_none())
        {
            if said.len() < LINES + 1 {
                said.push(line);
            }
        }

        // Where the empty line is missing, the number of the next cue is not part of this one.
        if lines.peek().is_some_and(|line| timing(line).is_some())
            && said
                .last()
                .is_some_and(|line| line.trim().parse::<u32>().is_ok())
        {
            said.pop();
        }

        if let Some(text) = lines_text(said.into_iter(), entities) {
            cues.add(start, end, text);
        }
    }
}

/// ASS and SSA: the "Dialogue" lines of the events, whose columns the "Format" line names.
fn ass(text: &str, cues: &mut Cues) {
    let mut events = false;
    // Where Start, End and Text are, and how many columns there are.
    let mut columns = (1, 2, 9, 10);

    for line in text.lines().map(bounded) {
        let line = line.trim_start();

        if line.starts_with('[') {
            events = line.trim_end().eq_ignore_ascii_case("[Events]");
            continue;
        }

        if !events {
            continue;
        }

        if let Some(format) = line.strip_prefix("Format:") {
            let names: Vec<&str> = format.split(',').map(str::trim).collect();
            let find = |wanted: &str| {
                names
                    .iter()
                    .position(|name| name.eq_ignore_ascii_case(wanted))
            };

            if let (Some(start), Some(end), Some(text)) = (find("Start"), find("End"), find("Text"))
                && text + 1 == names.len()
            {
                columns = (start, end, text, names.len());
            }
        } else if let Some(event) = line.strip_prefix("Dialogue:") {
            let (start, end, said, count) = columns;
            let fields: Vec<&str> = event.splitn(count, ',').collect();
            let at = |index: usize| fields.get(index).and_then(|field| time(field));

            if let (Some(start), Some(end), Some(text)) = (
                at(start),
                at(end),
                fields.get(said).and_then(|field| ass_text(field)),
            ) {
                cues.add(start, end, text);
            }
        }
    }
}

/// The cues of a subtitle file, whose kind shows in what it says.
pub fn parse(text: &str) -> Cues {
    let mut cues = Cues::default();
    let text = &*line_breaks(text);

    if text.starts_with("WEBVTT") {
        srt(text, true, &mut cues);
    } else if text.lines().take(200).any(|line| {
        let line = line.trim();
        line.eq_ignore_ascii_case("[Script Info]") || line.eq_ignore_ascii_case("[Events]")
    }) {
        ass(text, &mut cues);
    } else {
        srt(text, false, &mut cues);
    }

    cues
}

/// UTF-8, UTF-16 with a mark, or else the given code page.
fn decode(bytes: &[u8], code_page: u32) -> Cow<'_, str> {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| unit(*pair))
            .collect();

        String::from_utf16_lossy(&units)
    };

    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes).into(),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes).into(),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest),
        bytes => match std::str::from_utf8(bytes) {
            Ok(text) => text.into(),
            Err(_) => from_code_page(bytes, code_page).into(),
        },
    }
}

fn from_code_page(bytes: &[u8], code_page: u32) -> String {
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: the first call only counts, and the second writes into a buffer of that length.
    let units = unsafe {
        let length = MultiByteToWideChar(code_page, flags, bytes, None);
        let mut units = vec![0; length.max(0) as usize];
        MultiByteToWideChar(code_page, flags, bytes, Some(&mut units));

        units
    };

    String::from_utf16_lossy(&units)
}

/// Reads a subtitle file. It can be on a network, so this is not for the window's thread.
pub fn read(path: &Path) -> Result<Cues, &'static str> {
    let file = File::open(path).map_err(|_| UNREADABLE)?;

    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(UNREADABLE);
    }

    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNREADABLE)?;

    if bytes.len() as u64 > FILE_LIMIT {
        return Err(TOO_LARGE);
    }

    let cues = parse(&decode(&bytes, CP_ACP));

    if cues.is_empty() {
        return Err(NOTHING);
    }

    Ok(cues)
}

/// The cues of one track, in the order in which they start.
#[derive(Default)]
pub struct Cues {
    list: Vec<Cue>,
    /// The length of the longest one, which bounds how far back a shown one can start.
    longest: f64,
    bytes: usize,
}

impl Cues {
    /// What a cue keeps in memory.
    fn cost(text: &Text) -> usize {
        size_of::<Cue>()
            + size_of::<Text>()
            // The counts of the `Arc`.
            + 2 * size_of::<usize>()
            + text.text.capacity()
            + text.italic.capacity() * size_of::<Range<u32>>()
            + text.image.iter().flat_map(|image| &image.parts).fold(0, |all, part| {
                all + size_of::<ImagePart>() + part.pixels.len() + size_of_val(&part.colours[..])
            })
    }

    /// Takes a cue of a file, unless there is no room for it.
    pub fn add(&mut self, start: f64, end: f64, text: Text) {
        if self.list.len() < CUES && self.bytes < BYTES {
            self.insert(start, end, text);
        }
    }

    /// Takes a cue of a stream. Past `bytes`, the cues furthest from `position` go, for they are
    /// read again when playback goes back to them.
    pub fn add_streamed(&mut self, start: f64, end: f64, text: Text, position: f64, bytes: usize) {
        self.insert(start, end, text);
        self.make_room(position, bytes);
    }

    /// Takes what a picture subtitle shows from `start` on. Each one takes the place of the one
    /// before, and one without parts only ends that. An `end` of infinity waits for the next one.
    pub fn show(&mut self, start: f64, end: f64, text: Text, position: f64, bytes: usize) {
        if !start.is_finite() || end <= start {
            return;
        }

        let at = self.list.partition_point(|cue| cue.start < start);
        // One that was read before, as after a seek back, ends this one.
        let next = self.list[at..].iter().find(|cue| cue.start > start);
        let end = next.map_or(end, |next| next.start.min(end));
        let mut same = None;

        if let Some(before) = at.checked_sub(1).map(|before| &mut self.list[before]) {
            if before.end > start {
                before.end = start;
                self.longest = self.longest.max(start - before.start);
            }

            // Files repeat a picture for players that start there.
            if *before.text == text {
                same = Some(before.text.clone());
            }
        }

        if end.is_finite() {
            self.longest = self.longest.max(end - start);
        }

        if let Some(cue) = self.list.get_mut(at).filter(|cue| cue.start == start) {
            // Read before, with an end that is known by now.
            if *cue.text == text {
                cue.end = cue.end.min(end);
                return;
            }

            let gone = self.list.remove(at);
            self.bytes -= Self::cost(&gone.text);
        }

        if text
            .image
            .as_ref()
            .is_none_or(|image| image.parts.is_empty())
        {
            return;
        }

        self.bytes += Self::cost(&text);
        let text = same.unwrap_or_else(|| Arc::new(text));
        self.list.insert(at, Cue { start, end, text });
        self.make_room(position, bytes);
    }

    /// Playback leaves `from` for `target`, and reads on from there. What would end the picture that shows
    /// may never be read then, and DVB names an end that is much too late. So such a picture, and those
    /// after it, stay only when `target` is where they showed.
    pub fn leave(&mut self, from: f64, target: f64) {
        let mut gone = 0;
        self.list.retain(|cue| {
            let stays = cue.end <= from || (cue.start <= target && target <= from);

            if !stays {
                gone += Self::cost(&cue.text);
            }

            stays
        });
        self.bytes -= gone;
    }

    fn make_room(&mut self, position: f64, bytes: usize) {
        while (self.list.len() > CUES || self.bytes > bytes) && self.list.len() > 1 {
            let last = self.list.len() - 1;
            // The one that ended first: a long one can still show, however long ago it began.
            let ends = self.list.iter().map(|cue| cue.end).enumerate();
            let (first, end) = ends.min_by(|one, other| one.1.total_cmp(&other.1)).unwrap();
            let first_is_further = position - end > self.list[last].start - position;
            let gone = self
                .list
                .remove(if first_is_further { first } else { last });
            self.bytes -= Self::cost(&gone.text);
        }
    }

    /// Puts a cue in its place, unless it is there already, as after a seek back.
    fn insert(&mut self, start: f64, end: f64, text: Text) {
        if !(start.is_finite() && end.is_finite() && end > start) {
            return;
        }

        let from = self.list.partition_point(|cue| cue.start < start);
        let same = self.list[from..]
            .iter()
            .take_while(|cue| cue.start == start);
        let mut after = from;

        for cue in same {
            if cue.end == end && *cue.text == text {
                return;
            }

            after += 1;
        }

        if after - from >= SAME_START {
            return;
        }

        self.longest = self.longest.max(end - start);
        self.bytes += Self::cost(&text);
        let text = Arc::new(text);
        self.list.insert(after, Cue { start, end, text });
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The memory that the cues keep.
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// What is said at `time`, the one that started first at the top.
    pub fn at(&self, time: f64) -> Vec<Arc<Text>> {
        let started = self.list.partition_point(|cue| cue.start <= time);
        let mut shown: Vec<Arc<Text>> = self.list[..started]
            .iter()
            .rev()
            .take_while(|cue| cue.end.is_infinite() || cue.start >= time - self.longest)
            .filter(|cue| cue.end > time)
            .take(STACK)
            .map(|cue| cue.text.clone())
            .collect();
        shown.reverse();

        shown
    }

    #[cfg(test)]
    pub fn list(&self) -> &[Cue] {
        &self.list
    }
}

#[cfg(test)]
// The italic parts are lists of ranges, and a list of one is meant.
#[expect(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn said(cues: &Cues) -> Vec<(f64, f64, &str)> {
        cues.list()
            .iter()
            .map(|cue| (cue.start, cue.end, cue.text.text.as_str()))
            .collect()
    }

    #[test]
    fn srt_is_read_with_its_italics() {
        let cues = parse(
            "1\r\n00:00:01,500 --> 00:00:04,000 X1:10 X2:20\r\nHello <i>there</i>,\r\n<font color=\"red\">friend</font> {\\an8}\r\n\r\n\
             2\n01:02:03.25 --> 01:02:05\n<i>All of it\n3 < 4 and <3\n",
        );

        assert_eq!(
            said(&cues),
            [
                (1.5, 4.0, "Hello there,\nfriend"),
                (3723.25, 3725.0, "All of it\n3 < 4 and <3"),
            ]
        );
        assert_eq!(cues.list()[0].text.italic, [6..11]);
        assert_eq!(cues.list()[1].text.italic, [0..22]);
    }

    #[test]
    fn a_missing_empty_line_does_not_join_two_cues() {
        let cues = parse(
            "1\n00:00:01,000 --> 00:00:02,000\none\n2\n00:00:03,000 --> 00:00:04,000\n1984\n",
        );

        assert_eq!(said(&cues), [(1.0, 2.0, "one"), (3.0, 4.0, "1984")]);
    }

    #[test]
    fn webvtt_is_read_without_its_tags_and_notes() {
        let cues = parse(
            "WEBVTT - made up\n\nNOTE\nnot said\n\nSTYLE\n::cue { color: red }\n\nfirst\n00:01.000 --> 00:02.000 line:0 position:10%\n\
             <v Ana><c.loud>Fish &amp; chips</c> &lt;3<00:01.500> now</v>\n\n00:00:03.000 --> 00:00:04.000\n<i>über</i>\n",
        );

        assert_eq!(
            said(&cues),
            [(1.0, 2.0, "Fish & chips <3 now"), (3.0, 4.0, "über")]
        );
        assert_eq!(cues.list()[1].text.italic, [0..4]);
    }

    #[test]
    fn ass_is_shown_as_plain_text_without_its_drawings() {
        let cues = parse(
            "[Script Info]\nTitle: made up\n[V4+ Styles]\nDialogue: 0,0:00:00.00,0:00:09.00,a,,0,0,0,,not an event\n\
             [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Comment: 0,0:00:01.00,0:00:02.00,a,,0,0,0,,no\n\
             Dialogue: 0,0:00:01.00,0:00:02.50,a,,0,0,0,,{\\pos(1,2)\\i1}One,{\\i0} two\\Nthree\\hfour\\nfive\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,a,,0,0,0,,{\\p1}m 0 0 l 10 10{\\p0}after\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,a,,0,0,0,,{\\p1}m 0 0 l 10 10\n",
        );

        assert_eq!(
            said(&cues),
            [
                (1.0, 2.5, "One, two\nthree\u{a0}four five"),
                (3.0, 4.0, "after")
            ]
        );
        assert_eq!(cues.list()[0].text.italic, [0..4]);

        // SSA names its first column differently, and may order them as it likes.
        let cues =
            parse("[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,a, b\n");
        assert_eq!(said(&cues), [(1.0, 2.0, "a, b")]);
    }

    #[test]
    fn packets_of_every_kind_are_read() {
        let text = |codec: &str, data: &[u8]| packet(codec, data).map(|text| text.text);

        assert_eq!(text("subrip", b"<i>a</i>\nb\0"), Some("a\nb".into()));
        assert_eq!(text("webvtt", b"<v X>a &gt; b"), Some("a > b".into()));
        assert_eq!(text("text", b"plain"), Some("plain".into()));
        assert_eq!(
            text("ass", b"0,0,Default,,0,0,0,,a, {\\b1}b\\Nc"),
            Some("a, b\nc".into())
        );
        assert_eq!(text("ass", b"0,0,too short"), None);

        let mut data = vec![0, 7];
        data.extend(b"ab cd\nx");
        data.extend([0, 0, 0, 22]);
        data.extend(b"styl");
        data.extend([0, 1, 0, 3, 0, 5, 0, 1, 2, 18, 255, 255, 255, 255]);
        let styled = packet("mov_text", &data).unwrap();
        assert_eq!(
            (styled.text.as_str(), styled.italic),
            ("ab cd\nx", vec![3..5])
        );

        // An empty one clears the screen, and a cut one says nothing.
        assert_eq!(text("mov_text", &[0, 0]), None);
        assert_eq!(text("mov_text", &[0, 9, b'a']), None);
        assert_eq!(text("mov_text", &[0]), None);
    }

    #[test]
    fn text_is_utf8_utf16_with_a_mark_or_the_code_page() {
        assert_eq!(decode("héllo".as_bytes(), 1252), "héllo");
        assert_eq!(decode(b"\xef\xbb\xbfh\xc3\xa9", 1252), "hé");
        assert_eq!(decode(b"\xff\xfeh\0\xe9\0", 1252), "hé");
        assert_eq!(decode(b"\xfe\xff\0h\0\xe9", 1252), "hé");
        // Not UTF-8: the same bytes mean other letters on another PC.
        assert_eq!(decode(b"h\xe9 \xc0", 1252), "hé À");
        assert_eq!(decode(b"h\xe9 \xc0", 1251), "hй А");
    }

    #[test]
    fn damaged_and_hostile_files_stay_within_bounds() {
        for text in [
            "",
            "-->",
            "1\n00:00:01,000 -->\nx",
            "99:99 --> x\ny",
            "00:00:02,000 --> 00:00:01,000\nbackwards",
            "00:00:01,000 --> 00:00:01,000\nno time",
            "1234567890:00 --> 1234567891:00\nx",
            "WEBVTT",
            "[Events]\nDialogue: ,,,,\nDialogue:\nFormat: Text\n{\\p9}",
            "\0\0\0\0",
        ] {
            assert_eq!(said(&parse(text)), [], "{text:?}");
        }

        // A tag that never closes is text, and a line without end is cut.
        let endless = format!(
            "00:00:01,000 --> 00:00:02,000\n<i {}{{\\",
            "x".repeat(1_000_000)
        );
        let cues = parse(&endless);
        assert_eq!(cues.list()[0].text.text.chars().count(), LINE_CHARS);

        let tall = format!(
            "00:00:01,000 --> 00:00:02,000\n{}",
            "line\n".repeat(100_000)
        );
        assert_eq!(parse(&tall).list()[0].text.text.lines().count(), LINES);

        let long = format!(
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,a,,0,0,0,,{}",
            "\\N".repeat(100_000)
        );
        assert_eq!(said(&parse(&long)), []);

        let together: String = (0..60)
            .map(|second| format!("00:00:{second:02},000 --> 99:00:00,000\nsame\n\n"))
            .collect();
        assert_eq!(parse(&together).at(3600.0).len(), STACK);
    }

    fn words(text: &str) -> Text {
        Text {
            text: text.into(),
            ..Text::default()
        }
    }

    /// Cue `n` is at second `n`.
    fn numbered(count: usize, more: &str) -> String {
        (0..count)
            .map(|n| {
                format!(
                    "{}:{:02}:{:02},000 --> {}:{:02}:{:02},500\n{n} {more}\n\n",
                    n / 3600,
                    n / 60 % 60,
                    n % 60,
                    n / 3600,
                    n / 60 % 60,
                    n % 60,
                )
            })
            .collect()
    }

    #[test]
    fn a_file_over_a_limit_keeps_its_first_cues() {
        let shown = |cues: &Cues, time: f64| cues.at(time).first().map(|text| text.text.clone());
        let many = parse(&numbered(CUES + 1, ""));
        assert_eq!(many.list().len(), CUES);
        assert_eq!(shown(&many, 0.0).as_deref(), Some("0"));
        assert_eq!(shown(&many, 10_000.0).as_deref(), Some("10000"));
        assert_eq!(shown(&many, (CUES - 1) as f64).as_deref(), Some("19999"));
        assert_eq!(shown(&many, CUES as f64), None);

        let large = parse(&numbered(6000, &format!("{}\n", "x".repeat(150)).repeat(7)));
        let kept = large.list().len();
        assert!((1000..6000).contains(&kept), "{kept}");
        assert!(large.bytes < BYTES + 4000);
        assert!(large.list()[0].text.text.starts_with("0 x"));
        assert!(
            large.list()[kept - 1]
                .text
                .text
                .starts_with(&format!("{} x", kept - 1))
        );
    }

    #[test]
    fn a_stream_over_a_limit_drops_what_is_furthest_from_where_it_plays() {
        let room = Cues::cost(&words("0000")) * 10;
        let mut cues = Cues::default();
        let add = |cues: &mut Cues, second: u32| {
            let second = f64::from(second);
            let text = words(&format!("{second:04}"));
            cues.add_streamed(second, second + 0.5, text, second, room);
        };
        let starts =
            |cues: &Cues| -> Vec<f64> { cues.list().iter().map(|cue| cue.start).collect() };

        for second in 0..100 {
            add(&mut cues, second);
        }

        assert_eq!(starts(&cues), (90..100).map(f64::from).collect::<Vec<_>>());

        // A seek back reads the earlier ones again, and the latest make room.
        for second in 20..25 {
            add(&mut cues, second);
        }

        assert_eq!(starts(&cues)[..5], [20.0, 21.0, 22.0, 23.0, 24.0]);
        assert_eq!(cues.list().len(), 10);

        cues.add_streamed(30.0, 31.0, words("alone"), 30.0, 0);
        assert_eq!(cues.list().len(), 1);
    }

    /// A picture of one row of `width` pixels, or none.
    fn picture(width: u32) -> Text {
        let part = ImagePart {
            left: 0,
            top: 0,
            width,
            height: 1,
            pixels: vec![1; width as usize],
            colours: vec![[0; 4]; 256],
        };
        let parts = Vec::from_iter((width > 0).then_some(part));

        Text {
            image: Some(Image {
                screen: (1920, 1080),
                parts,
            }),
            ..Text::default()
        }
    }

    /// The width of the picture that shows, and 0 for none.
    fn width(cues: &Cues, time: f64) -> u32 {
        let shown = cues.at(time);
        assert!(shown.len() < 2);

        shown
            .first()
            .map_or(0, |text| text.image.as_ref().unwrap().parts[0].width)
    }

    #[test]
    fn a_picture_shows_until_the_next_one() {
        let mut cues = Cues::default();
        let show = |cues: &mut Cues, start: f64, width: u32| {
            cues.show(start, f64::INFINITY, picture(width), start, BYTES);
        };

        show(&mut cues, 1.0, 10);
        assert_eq!((width(&cues, 0.9), width(&cues, 500.0)), (0, 10));
        // The same again is not kept twice.
        show(&mut cues, 2.0, 10);
        assert!(Arc::ptr_eq(&cues.list()[0].text, &cues.list()[1].text));
        assert_eq!((width(&cues, 1.5), width(&cues, 2.5)), (10, 10));
        show(&mut cues, 3.0, 20);
        show(&mut cues, 4.0, 0);
        assert_eq!((width(&cues, 2.9), width(&cues, 3.0)), (10, 20));
        assert_eq!(width(&cues, 4.0), 0);

        // Read again after a seek back: each keeps its end.
        show(&mut cues, 1.0, 10);
        assert_eq!((width(&cues, 2.9), width(&cues, 3.5)), (10, 20));
        show(&mut cues, 3.0, 20);
        assert_eq!((width(&cues, 3.5), width(&cues, 4.5)), (20, 0));

        // One that says its own end.
        cues.show(6.0, 7.0, picture(30), 6.0, BYTES);
        assert_eq!((width(&cues, 6.5), width(&cues, 7.5)), (30, 0));
    }

    #[test]
    fn the_same_picture_again_shows_as_long_as_all_of_them() {
        let mut cues = Cues::default();
        let mut show = |start: f64, end: f64| {
            cues.show(start, end, picture(10), start, BYTES);

            [2.5, 4.0, 5.5].map(|time| width(&cues, time))
        };

        assert_eq!(show(1.0, 3.0), [10, 0, 0]);
        assert_eq!(show(3.0, 5.0), [10, 10, 0]);
        assert_eq!(show(5.0, 6.0), [10, 10, 10]);
        // Read once more after a jump back, also when the packet does not say the end.
        assert_eq!(show(3.0, 5.0), [10, 10, 10]);
        assert_eq!(show(3.0, f64::INFINITY), [10, 10, 10]);
        assert_eq!(width(&cues, 6.5), 0);
    }

    #[test]
    fn a_picture_that_is_read_after_a_later_one_ends_there() {
        let mut cues = Cues::default();
        cues.show(8.0, f64::INFINITY, picture(10), 8.0, BYTES);
        cues.show(9.0, f64::INFINITY, picture(0), 9.0, BYTES);
        // Back to 6 s, where the same picture shows, and on from there.
        cues.show(6.0, f64::INFINITY, picture(10), 6.0, BYTES);
        cues.show(8.0, f64::INFINITY, picture(10), 8.0, BYTES);
        cues.show(9.0, f64::INFINITY, picture(0), 9.0, BYTES);
        assert_eq!([7.0, 8.5, 9.5].map(|time| width(&cues, time)), [10, 10, 0]);
    }

    #[test]
    fn a_picture_that_shows_is_not_dropped_for_later_ones() {
        let mut cues = Cues::default();
        let room = Cues::cost(&picture(5000)) * 2;
        cues.show(0.0, 60.0, picture(5000), 0.0, room);
        cues.show(61.0, 62.0, picture(5000), 50.0, room);
        cues.show(63.0, 64.0, picture(5000), 50.0, room);
        assert_eq!(width(&cues, 50.0), 5000);
    }

    #[test]
    fn a_picture_without_an_end_does_not_stay_after_a_jump() {
        let open = || {
            let mut cues = Cues::default();
            cues.show(1.0, 2.0, picture(5), 1.0, BYTES);
            cues.show(10.0, f64::INFINITY, picture(10), 10.0, BYTES);

            cues
        };

        // Another speed or sound track goes to where it plays already.
        let mut cues = open();
        cues.leave(12.0, 12.0);
        assert_eq!(width(&cues, 12.0), 10);

        for target in [5.0, 60.0] {
            let mut cues = open();
            cues.leave(12.0, target);
            assert_eq!((width(&cues, 12.0), width(&cues, 1.5)), (0, 5));
            assert_eq!(cues.bytes, Cues::cost(&picture(5)));
        }

        // DVB says an end that the next page would have cut short.
        let mut cues = Cues::default();
        cues.show(2.0, 32.0, picture(10), 2.0, BYTES);
        cues.leave(2.5, 15.0);
        assert_eq!(width(&cues, 15.0), 0);
    }

    #[test]
    fn a_long_text_does_not_keep_out_the_ones_after_it() {
        let text = |text: &str| Text {
            text: text.into(),
            ..Text::default()
        };
        let mut cues = Cues::default();
        let room = Cues::cost(&text("0")) * 10;
        cues.add_streamed(0.0, 50.1, text("sign"), 0.0, room);

        for second in 1..100 {
            let start = f64::from(second);
            cues.add_streamed(start, start + 0.5, text("line"), start - 0.5, room);
            let shown = if second <= 50 { 2 } else { 1 };
            assert_eq!(cues.at(start).len(), shown, "at {second} s");
        }
    }

    #[test]
    fn pictures_over_a_limit_drop_what_is_furthest_from_where_it_plays() {
        let mut cues = Cues::default();
        let room = Cues::cost(&picture(5000)) * 3;

        for second in 0..50 {
            let start = f64::from(second);
            cues.show(start, start + 0.5, picture(5000), start, room);
        }

        assert_eq!((cues.list().len(), width(&cues, 49.1)), (3, 5000));
        assert!(cues.bytes <= room);
    }

    #[test]
    fn cues_that_start_together_have_a_limit() {
        let mut cues = Cues::default();

        for number in 0..1000 {
            cues.add(1.0, 2.0, words(&number.to_string()));
        }

        assert_eq!(cues.list().len(), SAME_START);
    }

    #[test]
    fn a_tag_that_closes_far_away_is_text() {
        let text = |codec: &str, data: &str| packet(codec, data.as_bytes()).unwrap().text;
        let tag = format!("<b {}>word", "x".repeat(TAG_BYTES));
        assert!(text("subrip", &tag).starts_with("<b x"));
        let block = format!("0,0,,,0,0,0,,{{{}}}word", "x".repeat(LINE_BYTES));
        assert!(text("ass", &block).starts_with("{x"));

        // Nothing but openings, with the end far away.
        for (codec, data) in [
            ("subrip", format!("{}>", "<".repeat(31_999))),
            ("subrip", format!("{}}}", "{\\".repeat(20_000))),
            ("ass", format!("0,0,,,0,0,0,,{}}}", "{".repeat(40_000))),
        ] {
            assert!(packet(codec, data.as_bytes()).is_some());
        }
    }

    #[test]
    fn an_override_reset_ends_italics_and_drawing() {
        let said = |data: &str| packet("ass", format!("0,0,,,0,0,0,,{data}").as_bytes()).unwrap();

        let styled = said("{\\i1}one{\\r} two");
        assert_eq!(
            (styled.text.as_str(), styled.italic),
            ("one two", vec![0..3])
        );
        assert_eq!(said("{\\p1}m 0 0{\\rDefault}words").text, "words");
    }

    #[test]
    fn text_of_mp4_may_be_utf_16_and_end_its_lines_with_cr() {
        let said = |text: &[u8]| {
            let mut data = (text.len() as u16).to_be_bytes().to_vec();
            data.extend_from_slice(text);

            packet("mov_text", &data).unwrap().text
        };

        assert_eq!(said(b"\xfe\xff\0h\0\xe9"), "hé");
        assert_eq!(said(b"\xff\xfeh\0\xe9\0"), "hé");
        assert_eq!(said(b"one\rtwo\r\nthree"), "one\ntwo\nthree");
    }

    #[test]
    fn lines_may_end_with_cr_alone() {
        let cues = parse("1\r00:00:01,000 --> 00:00:02,000\rone\rtwo\r\r");
        assert_eq!(said(&cues), [(1.0, 2.0, "one\ntwo")]);
        assert_eq!(packet("subrip", b"one\rtwo").unwrap().text, "one\ntwo");
    }

    #[test]
    fn a_cue_is_shown_from_its_start_to_its_end() {
        let mut cues = Cues::default();
        let shown = |cues: &Cues, time: f64| -> Vec<String> {
            cues.at(time).iter().map(|text| text.text.clone()).collect()
        };
        cues.add(5.0, 7.0, words("later"));
        cues.add(1.0, 10.0, words("long"));
        cues.add(5.0, 6.0, words("also"));
        // Read again after a seek.
        cues.add(5.0, 7.0, words("later"));
        cues.add(f64::NAN, 7.0, words("never"));

        assert_eq!(shown(&cues, 0.9), [""; 0]);
        assert_eq!(shown(&cues, 1.0), ["long"]);
        assert_eq!(shown(&cues, 5.0), ["long", "later", "also"]);
        assert_eq!(shown(&cues, 6.0), ["long", "later"]);
        assert_eq!(shown(&cues, 7.0), ["long"]);
        assert_eq!(shown(&cues, 10.0), [""; 0]);
    }

    #[test]
    fn a_file_that_is_too_large_or_says_nothing_is_refused() {
        let folder = std::env::temp_dir().join(format!("feather-subtitle-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let large = folder.join("large.srt");
        std::fs::write(&large, vec![b'\n'; FILE_LIMIT as usize + 1]).unwrap();
        assert_eq!(read(&large).err(), Some(TOO_LARGE));

        let none = folder.join("none.srt");
        std::fs::write(&none, b"nothing here").unwrap();
        assert_eq!(read(&none).err(), Some(NOTHING));
        assert_eq!(read(&folder.join("missing.srt")).err(), Some(UNREADABLE));
        assert_eq!(read(&folder).err(), Some(UNREADABLE));

        std::fs::remove_dir_all(&folder).unwrap();
    }
}
