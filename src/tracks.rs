//! What the sound and subtitle tracks of a file are called, and which subtitles are on when it
//! opens.

use std::path::{Path, PathBuf};

use crate::memory::Choice;
use crate::playlist::same_path;
use crate::subtitle::{self, Cues, Text};

/// The languages of ISO 639, a line for each: the two letter code or "-", the three letter codes,
/// and the English name. Files use either kind.
const LANGUAGES: &str = include_str!("languages.txt");
const EXTENSIONS: [&str; 4] = ["srt", "ass", "ssa", "vtt"];
/// What the cues of all streams of a file can keep together.
const STREAM_BYTES: usize = 12 * 1024 * 1024;

/// The English name of a language code such as "en", "eng" or "en-US", or of a name.
pub fn language(code: &str) -> Option<&'static str> {
    let code = code.to_ascii_lowercase();
    let mut parts = code.split(['-', '_']);
    let short = parts.next().unwrap_or_default();
    // What may follow a code: a script such as "Hant" and a region such as "BR" or "419".
    let tagged = parts.all(|part| match part.len() {
        2 | 4 => part.bytes().all(|byte| byte.is_ascii_alphabetic()),
        3 => part.bytes().all(|byte| byte.is_ascii_digit()),
        _ => false,
    });

    LANGUAGES.lines().find_map(|line| {
        let mut fields = line.splitn(3, ' ');
        let (two, three, name) = (fields.next()?, fields.next()?, fields.next()?);
        let by_code = tagged && (short == two || three.split(',').any(|one| one == short));
        // Only the common languages go by their names: some of the others are common words.
        let by_name = two != "-" && code.eq_ignore_ascii_case(name);

        (by_code || by_name).then_some(name)
    })
}

/// What a file says about one of its tracks.
#[derive(Clone, Debug, Default)]
pub struct Described {
    pub language: String,
    pub title: String,
    pub codec: String,
    /// 0 for subtitles.
    pub channels: i32,
}

fn channels_text(channels: i32) -> String {
    match channels {
        1 => "Mono".into(),
        2 => "Stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        0 => String::new(),
        channels => format!("{channels} channels"),
    }
}

fn codec_text(codec: &str) -> String {
    match codec {
        "subrip" | "srt" => "SRT".into(),
        "ass" | "ssa" => "ASS".into(),
        "webvtt" => "WebVTT".into(),
        "mov_text" => "Text".into(),
        "hdmv_pgs_subtitle" => "PGS".into(),
        "dvd_subtitle" => "DVD".into(),
        "dvb_subtitle" => "DVB".into(),
        "eac3" => "E-AC-3".into(),
        "ac3" => "AC-3".into(),
        codec if codec.starts_with("pcm_") => "PCM".into(),
        codec => codec.to_uppercase(),
    }
}

/// Such as "English" or "English, Commentary", or "Track 3" without either. Equal names get their
/// channels or format, and at last a number.
pub fn names(tracks: &[&Described]) -> Vec<String> {
    let mut names: Vec<String> = tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            let language = language(&track.language);
            // A title that only says the language again adds nothing.
            let title = Some(track.title.as_str())
                .filter(|title| !title.is_empty() && language != Some(*title));

            match (language, title) {
                (Some(language), Some(title)) => format!("{language}, {title}"),
                (Some(language), None) => language.into(),
                (None, Some(title)) => title.into(),
                (None, None) => format!("Track {}", index + 1),
            }
        })
        .collect();
    let channels = |index: usize| channels_text(tracks[index].channels);
    let codec = |index: usize| codec_text(&tracks[index].codec);
    let adds: [&dyn Fn(usize) -> String; 2] = [&channels, &codec];

    for add in adds {
        let before = names.clone();

        for (index, name) in names.iter_mut().enumerate() {
            let equal: Vec<usize> = (0..before.len())
                .filter(|other| before[*other] == before[index])
                .collect();
            let tells = equal.iter().any(|other| add(*other) != add(index));
            let added = add(index);

            if tells && !added.is_empty() {
                *name = format!("{name} {added}");
            }
        }
    }

    let before = names.clone();

    for (index, name) in names.iter_mut().enumerate() {
        let earlier = before[..index]
            .iter()
            .filter(|other| **other == before[index]);

        match earlier.count() {
            0 => {}
            count => *name = format!("{name} {}", count + 1),
        }
    }

    names
}

/// Where a subtitle track comes from.
#[derive(Clone, Debug)]
pub enum Source {
    /// A stream of the file, by its number.
    Stream(i32),
    /// A file beside the video, or one that was opened.
    File(PathBuf),
}

impl PartialEq for Source {
    fn eq(&self, other: &Source) -> bool {
        match (self, other) {
            (Source::Stream(one), Source::Stream(other)) => one == other,
            (Source::File(one), Source::File(other)) => same_path(one, other),
            _ => false,
        }
    }
}

/// The subtitles that are on when a file opens: what the user chose last for it, or else a track
/// that is flagged, or else a file beside the video, or else none. While the files beside it are
/// still looked for, `searched` is false, and a choice of one of them waits.
fn start(tracks: &[Subtitle], remembered: Option<&Choice>, searched: bool) -> Option<usize> {
    let find = |wanted: &dyn Fn(&Subtitle) -> bool| {
        tracks
            .iter()
            .position(|track| track.supported && wanted(track))
    };

    let chosen = match remembered {
        Some(Choice::Off) => return None,
        Some(Choice::Track(stream)) => find(&|track| track.source == Source::Stream(*stream)),
        Some(Choice::File(path)) => {
            let found = find(&|track| track.source == Source::File(path.clone()));

            if found.is_none() && !searched {
                return None;
            }

            found
        }
        None => None,
    };

    chosen
        .or_else(|| find(&|track| track.flagged))
        .or_else(|| find(&|track| matches!(track.source, Source::File(_))))
}

/// A sound track as the menu shows it.
pub struct Sound {
    pub stream: i32,
    pub name: String,
    /// The line of a music window.
    pub format: String,
}

#[derive(Default)]
pub struct Sounds {
    pub list: Vec<Sound>,
    /// The one that was asked for, which the menu marks. None when none can be played.
    pub on: Option<usize>,
    /// The one that is decoded.
    pub playing: Option<usize>,
    /// What the user chose for this file and could hear, now or before.
    pub chosen: Option<i32>,
}

impl Sounds {
    /// The tracks of a file whose decoder plays the stream `playing`.
    pub fn new(list: Vec<Sound>, playing: Option<i32>, chosen: Option<i32>) -> Sounds {
        let on = list.iter().position(|sound| Some(sound.stream) == playing);

        Sounds {
            list,
            on,
            playing: on,
            chosen,
        }
    }

    /// The user's choice, which is remembered once it plays. Returns whether another track is
    /// asked for now.
    pub fn choose(&mut self, index: usize) -> bool {
        let Some(sound) = self.list.get(index) else {
            return false;
        };

        if self.playing == Some(index) {
            self.chosen = Some(sound.stream);
        }

        let changed = self.on != Some(index);
        self.on = Some(index);

        changed
    }

    /// The stream that is asked for.
    pub fn stream(&self) -> Option<i32> {
        self.list.get(self.on?).map(|sound| sound.stream)
    }

    /// The decoder was asked for `stream`, and plays `playing` now. Returns false when it could
    /// not take that stream.
    pub fn switched(&mut self, stream: i32, playing: Option<i32>) -> bool {
        self.playing = self
            .list
            .iter()
            .position(|sound| Some(sound.stream) == playing);

        if playing == Some(stream) {
            self.chosen = Some(stream);
            return true;
        }

        // A later wish is still to be tried.
        if self.stream() == Some(stream) {
            self.on = self.playing;
        }

        false
    }
}

pub struct Subtitle {
    pub source: Source,
    pub described: Described,
    pub name: String,
    /// Feather can show it.
    pub supported: bool,
    /// Flagged as forced or as the default.
    pub flagged: bool,
    pub cues: Cues,
}

impl Subtitle {
    /// It gets its name among the others, from `Subtitles::add`.
    pub fn new(source: Source, described: Described, supported: bool, flagged: bool) -> Subtitle {
        Subtitle {
            source,
            described,
            name: String::new(),
            supported,
            flagged,
            cues: Cues::default(),
        }
    }

    /// The stream that is read only while it is on, for pictures take more memory than text.
    fn picture_stream(&self) -> Option<i32> {
        match self.source {
            Source::Stream(stream) if subtitle::is_picture(&self.described.codec) => Some(stream),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Subtitles {
    pub list: Vec<Subtitle>,
    pub on: Option<usize>,
    /// What the user chose for this file and could see, now or before.
    pub chosen: Option<Choice>,
    /// Seconds that they are shown later than the file says.
    pub offset: f64,
    /// Counts the user's wishes, to tell an old one from the latest.
    pub asked: u64,
    /// The wish that turned `on` on, or 0 for what the file opened with.
    request: u64,
    /// The last one that could be shown, which a choice that fails goes back to.
    kept: Option<usize>,
}

impl Subtitles {
    /// Adds tracks and names all of them, for equal names are told apart. It takes longer the more
    /// there are, so add them together.
    pub fn add(&mut self, tracks: impl IntoIterator<Item = Subtitle>) {
        self.list.extend(tracks);
        let described: Vec<&Described> = self.list.iter().map(|one| &one.described).collect();
        let names = names(&described);

        for (subtitle, name) in self.list.iter_mut().zip(names) {
            subtitle.name = name;
        }
    }

    /// The track that is on.
    pub fn shown(&self) -> Option<&Subtitle> {
        self.list.get(self.on?)
    }

    /// The stream of picture subtitles that is on.
    pub fn picture_stream(&self) -> Option<i32> {
        self.shown()?.picture_stream()
    }

    /// The decoder is still to open the picture track that is on.
    pub fn waits(&self) -> bool {
        self.picture_stream().is_some() && self.kept != self.on
    }

    /// The decoder was asked for the pictures of `stream`, and can show them or not. Returns false when
    /// something else is wished for by now.
    pub fn switched(&mut self, stream: i32, works: bool) -> bool {
        let Some(index) = self.find(&Source::Stream(stream)) else {
            return false;
        };
        self.list[index].supported &= works;

        if self.on != Some(index) {
            return false;
        }

        if works {
            self.confirm();
        } else if self.request == 0 {
            // At the start, the next one in line.
            self.pick(true);
        } else {
            self.on = self.kept.filter(|kept| *kept != index);
        }

        true
    }

    /// Playback goes from one time of the file to another.
    pub fn leave(&mut self, from: f64, target: f64) {
        for subtitle in self
            .list
            .iter_mut()
            .filter(|one| one.picture_stream().is_some())
        {
            subtitle
                .cues
                .leave(from - self.offset, target - self.offset);
        }
    }

    /// Turns on what a file opens with, unless the user chose since. `searched` says that the files
    /// beside the video are all there.
    pub fn start(&mut self, searched: bool) {
        if self.asked == 0 {
            self.pick(searched);
        }
    }

    fn pick(&mut self, searched: bool) {
        self.on = start(&self.list, self.chosen.as_ref(), searched);

        if self.to_read().is_none() && !self.waits() {
            self.confirm();
        }
    }

    /// The user's choice of a track, or of none. A track that cannot be shown is no choice.
    pub fn choose(&mut self, index: Option<usize>) {
        if index.is_some_and(|index| !self.list.get(index).is_some_and(|one| one.supported)) {
            return;
        }

        self.asked += 1;
        self.request = self.asked;
        self.on = index;

        // A file is remembered once it is read, and pictures once their decoder is open.
        if self.to_read().is_none() && !self.waits() {
            self.confirm();
        }
    }

    /// What is on can be shown. A choice of the user is remembered now, and the files and the pictures
    /// that are off give up their cues, to be read again when they are chosen.
    fn confirm(&mut self) {
        self.kept = self.on;

        if self.request > 0 {
            self.chosen = Some(match self.on.map(|on| &self.list[on].source) {
                None => Choice::Off,
                Some(Source::Stream(stream)) => Choice::Track(*stream),
                Some(Source::File(path)) => Choice::File(path.clone()),
            });
        }

        for (index, subtitle) in self.list.iter_mut().enumerate() {
            let read_again =
                matches!(subtitle.source, Source::File(_)) || subtitle.picture_stream().is_some();

            if Some(index) != self.on && read_again {
                subtitle.cues = Cues::default();
            }
        }
    }

    /// The end of the read of a file that the wish `request` turned on. Returns what to tell the
    /// user.
    pub fn read(
        &mut self,
        index: usize,
        request: u64,
        cues: Result<Cues, &'static str>,
    ) -> Option<&'static str> {
        match cues {
            Ok(cues) => {
                // The cues of a track that is off would only take memory.
                if self.on == Some(index) || self.kept == Some(index) {
                    self.list[index].cues = cues;
                }

                if self.on == Some(index) {
                    self.confirm();
                }

                None
            }
            Err(why) => {
                // An old read that fails says nothing: the file was read since, or is wanted anew.
                if request != self.request
                    || self.on != Some(index)
                    || !self.list[index].cues.is_empty()
                {
                    return None;
                }

                self.list[index].supported = false;

                if request == 0 {
                    // At the start, the next one in line.
                    self.pick(true);
                } else {
                    self.on = self.kept;
                }

                Some(why)
            }
        }
    }

    /// A file that the user opened as their wish number `asked` was read. It is shown unless they
    /// wished for something else since.
    pub fn opened(&mut self, index: usize, asked: u64, cues: Cues) {
        self.list[index].supported = true;

        if asked == self.asked {
            self.list[index].cues = cues;
            self.on = Some(index);
            self.request = asked;
            self.confirm();
        }
    }

    /// Takes a cue of a stream. `position` is the time of the cues that are wanted now.
    pub fn hear(&mut self, stream: i32, start: f64, end: f64, text: Text, position: f64) {
        let streams = self
            .list
            .iter()
            .filter(|one| {
                one.supported
                    && matches!(one.source, Source::Stream(_))
                    && one.picture_stream().is_none()
            })
            .count();
        let bytes = subtitle::BYTES.min(STREAM_BYTES / streams.max(1));

        if let Some(index) = self.find(&Source::Stream(stream)) {
            let cues = &mut self.list[index].cues;

            if text.image.is_none() {
                cues.add_streamed(start, end, text, position, bytes);
            } else if self.on == Some(index) {
                cues.show(start, end, text, position, subtitle::BYTES);
            }
        }
    }

    /// What comes after the track that is on: the next one that can be shown, and none after the
    /// last.
    pub fn next(&self) -> Option<usize> {
        let from = self.on.map_or(0, |on| on + 1);

        (from..self.list.len()).find(|index| self.list[*index].supported)
    }

    /// The file that is on and not read yet, and the wish to hand to `read`.
    pub fn to_read(&self) -> Option<(PathBuf, u64)> {
        let subtitle = self.shown()?;

        match &subtitle.source {
            Source::File(path) if subtitle.cues.is_empty() => Some((path.clone(), self.request)),
            _ => None,
        }
    }

    pub fn find(&self, source: &Source) -> Option<usize> {
        self.list
            .iter()
            .position(|subtitle| subtitle.source == *source)
    }
}

fn is_subtitle_extension(extension: &str) -> bool {
    EXTENSIONS
        .iter()
        .any(|one| extension.eq_ignore_ascii_case(one))
}

pub fn is_subtitle_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(is_subtitle_extension)
}

/// Whether a file named `candidate` holds the subtitles of the video named `video`: the same name,
/// or the same name plus a language, such as "Film.en.srt". Returns that language.
pub fn beside(video: &str, candidate: &str) -> Option<String> {
    let (stem, extension) = candidate.rsplit_once('.')?;

    if !is_subtitle_extension(extension) {
        return None;
    }

    let video = video.rsplit_once('.').map_or(video, |(stem, _)| stem);
    let (start, rest) = stem.split_at_checked(video.len())?;

    if start.to_lowercase() != video.to_lowercase() {
        return None;
    }

    if rest.is_empty() {
        return Some(String::new());
    }

    let code = rest.strip_prefix('.')?;

    language(code).map(|_| code.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subtitle::{Image, ImagePart};

    fn track(language: &str, title: &str, codec: &str, channels: i32) -> Described {
        Described {
            language: language.into(),
            title: title.into(),
            codec: codec.into(),
            channels,
        }
    }

    fn named(tracks: &[Described]) -> Vec<String> {
        names(&tracks.iter().collect::<Vec<_>>())
    }

    #[test]
    fn a_track_is_named_by_its_language_and_title() {
        let tracks = [
            track("eng", "", "aac", 2),
            track("en", "Commentary", "aac", 2),
            track("", "", "aac", 2),
            track("xx", "Music only", "aac", 2),
            track("ind", "Indonesian", "aac", 2),
        ];

        assert_eq!(
            named(&tracks),
            [
                "English",
                "English, Commentary",
                "Track 3",
                "Music only",
                "Indonesian"
            ]
        );
    }

    #[test]
    fn equal_names_are_told_apart() {
        let by_channels = [track("eng", "", "ac3", 6), track("eng", "", "aac", 2)];
        assert_eq!(named(&by_channels), ["English 5.1", "English Stereo"]);

        let by_codec = [
            track("eng", "", "subrip", 0),
            track("eng", "", "hdmv_pgs_subtitle", 0),
        ];
        assert_eq!(named(&by_codec), ["English SRT", "English PGS"]);

        let by_nothing = [track("ger", "", "aac", 2), track("deu", "", "aac", 2)];
        assert_eq!(named(&by_nothing), ["German", "German 2"]);
    }

    /// A subtitle stream, which Feather knows unless it is teletext.
    fn stream(number: i32, language: &str, codec: &str, flagged: bool) -> Subtitle {
        let supported = codec != "dvb_teletext";
        let described = track(language, "", codec, 0);

        Subtitle::new(Source::Stream(number), described, supported, flagged)
    }

    #[test]
    fn choosing_goes_round_the_tracks_that_can_be_shown() {
        let mut subtitles = Subtitles::default();
        subtitles.add([
            stream(2, "eng", "subrip", false),
            stream(3, "eng", "dvb_teletext", false),
            stream(4, "ind", "subrip", true),
        ]);
        assert_eq!(subtitles.list[0].name, "English SRT");

        subtitles.start(true);
        assert_eq!(subtitles.on, Some(2));
        assert_eq!(subtitles.next(), None);

        subtitles.choose(None);
        assert_eq!((subtitles.on, subtitles.next()), (None, Some(0)));
        assert_eq!(subtitles.chosen, Some(Choice::Off));

        subtitles.choose(subtitles.next());
        assert_eq!(subtitles.next(), Some(2));

        // Teletext cannot be chosen, and a late search changes nothing that the user did.
        subtitles.choose(Some(1));
        subtitles.start(true);
        assert_eq!((subtitles.on, subtitles.asked), (Some(0), 2));
        assert_eq!(subtitles.chosen, Some(Choice::Track(2)));
    }

    fn cues(words: &str) -> Cues {
        subtitle::parse(&format!("00:00:01,000 --> 00:00:02,000\n{words}"))
    }

    fn file(subtitles: &mut Subtitles, name: &str) {
        let described = track("", name, "srt", 0);
        let source = Source::File(name.into());
        subtitles.add([Subtitle::new(source, described, true, false)]);
    }

    fn chosen(name: &str) -> Option<Choice> {
        Some(Choice::File(name.into()))
    }

    #[test]
    fn a_file_is_remembered_once_it_is_read_and_a_failure_goes_back() {
        let mut subtitles = Subtitles::default();
        file(&mut subtitles, "a.srt");
        file(&mut subtitles, "b.srt");

        subtitles.choose(Some(0));
        assert_eq!((subtitles.on, &subtitles.chosen), (Some(0), &None));
        assert_eq!(subtitles.read(0, 1, Ok(cues("a"))), None);
        assert_eq!(subtitles.chosen, chosen("a.srt"));

        subtitles.choose(Some(1));
        assert_eq!(subtitles.read(1, 2, Err("why")), Some("why"));
        assert_eq!(
            (subtitles.on, &subtitles.chosen),
            (Some(0), &chosen("a.srt"))
        );
        assert!(!subtitles.list[0].cues.is_empty());
        assert!(!subtitles.list[1].supported);
    }

    #[test]
    fn an_old_read_changes_nothing() {
        let mut subtitles = Subtitles::default();
        file(&mut subtitles, "a.srt");
        file(&mut subtitles, "b.srt");

        // The same file twice, and the read that was asked first fails last.
        subtitles.choose(Some(0));
        subtitles.choose(Some(0));
        assert_eq!(subtitles.read(0, 1, Err("old")), None);
        assert_eq!((subtitles.on, subtitles.list[0].supported), (Some(0), true));
        assert_eq!(subtitles.read(0, 2, Ok(cues("a"))), None);
        assert_eq!(subtitles.read(0, 1, Err("old")), None);
        assert_eq!(subtitles.on, Some(0));

        // Another one was chosen since: the first keeps quiet, and takes no memory.
        subtitles.choose(Some(1));
        subtitles.choose(None);
        assert_eq!(subtitles.read(1, 3, Ok(cues("b"))), None);
        assert!(subtitles.list[1].cues.is_empty());
        assert_eq!(subtitles.chosen, Some(Choice::Off));
    }

    #[test]
    fn at_the_start_the_next_one_is_taken_when_a_file_cannot_be_read() {
        let mut subtitles = Subtitles {
            chosen: chosen("gone.srt"),
            ..Subtitles::default()
        };
        file(&mut subtitles, "film.srt");
        file(&mut subtitles, "film.en.srt");
        file(&mut subtitles, "gone.srt");
        subtitles.start(true);

        for (index, next) in [(2, Some(0)), (0, Some(1)), (1, None)] {
            assert_eq!(subtitles.on, Some(index));
            assert_eq!(subtitles.read(index, 0, Err("why")), Some("why"));
            assert_eq!(subtitles.on, next);
        }

        // What the user chose before stays remembered.
        assert_eq!(subtitles.chosen, chosen("gone.srt"));
    }

    #[test]
    fn files_that_are_off_give_up_their_cues() {
        let mut subtitles = Subtitles::default();

        for number in 0..8 {
            file(&mut subtitles, &format!("{number}.srt"));
            let asked = number as u64;
            subtitles.asked = asked;
            subtitles.opened(number, asked, cues("some words"));
        }

        let kept = subtitles.list.iter().filter(|one| !one.cues.is_empty());
        assert_eq!(kept.count(), 1);
        subtitles.choose(Some(0));
        assert_eq!(
            subtitles.to_read().map(|wanted| wanted.0),
            Some("0.srt".into())
        );
        assert_eq!(subtitles.find(&Source::File("7.SRT".into())), Some(7));
    }

    #[test]
    fn the_streams_of_a_file_share_their_memory() {
        let mut subtitles = Subtitles::default();
        subtitles.add((0..64).map(|number| stream(number, "en", "subrip", false)));
        // Each stream says a little more than its share.
        let words = "x".repeat(10_000);

        for stream in 0..64 {
            for second in 0..25 {
                let second = f64::from(second);
                let text = Text {
                    text: words.clone(),
                    ..Text::default()
                };
                subtitles.hear(stream, second, second + 1.0, text, second);
            }
        }

        let all: usize = subtitles.list.iter().map(|one| one.cues.bytes()).sum();
        assert!(all <= STREAM_BYTES, "{all}");
        assert!(all > STREAM_BYTES / 2, "{all}");
    }

    #[test]
    fn a_picture_track_is_read_only_while_it_is_on() {
        let picture = |start: f64| Text {
            image: Some(Image {
                screen: (1920, 1080),
                parts: vec![ImagePart {
                    left: 0,
                    top: 0,
                    width: 1,
                    height: 1,
                    pixels: vec![start as u8],
                    colours: vec![[0; 4]; 256],
                }],
            }),
            ..Text::default()
        };
        let mut subtitles = Subtitles::default();
        subtitles.add([
            stream(2, "eng", "subrip", false),
            stream(3, "eng", "hdmv_pgs_subtitle", false),
        ]);
        assert_eq!(subtitles.picture_stream(), None);
        subtitles.hear(3, 1.0, f64::INFINITY, picture(1.0), 1.0);
        assert!(subtitles.list[1].cues.is_empty());

        subtitles.choose(Some(1));
        subtitles.switched(3, true);
        assert_eq!(subtitles.picture_stream(), Some(3));
        subtitles.hear(3, 1.0, f64::INFINITY, picture(1.0), 1.0);
        subtitles.hear(3, 5.0, f64::INFINITY, picture(5.0), 5.0);
        // Shown two seconds later than the file says, so 6 s of the film is 4 s of the subtitles.
        subtitles.offset = 2.0;
        subtitles.leave(6.0, 3.0);
        assert_eq!(subtitles.list[1].cues.list().len(), 1);

        subtitles.choose(Some(0));
        assert!(subtitles.list[1].cues.is_empty());
    }

    #[test]
    fn a_picture_track_that_cannot_be_shown_leaves_the_one_before_it_on() {
        let tracks = |flagged| {
            [
                stream(2, "eng", "hdmv_pgs_subtitle", flagged),
                stream(3, "eng", "dvd_subtitle", flagged),
                stream(4, "eng", "subrip", false),
            ]
        };
        let mut subtitles = Subtitles::default();
        subtitles.add(tracks(false));
        subtitles.choose(Some(0));
        assert_eq!(subtitles.chosen, None);
        subtitles.switched(2, true);
        assert_eq!(subtitles.chosen, Some(Choice::Track(2)));

        subtitles.choose(Some(1));
        subtitles.switched(3, false);
        assert_eq!((subtitles.on, subtitles.next()), (Some(0), Some(2)));
        assert_eq!(subtitles.chosen, Some(Choice::Track(2)));
        // It is opened again, and fails this time.
        subtitles.switched(2, false);
        assert_eq!(subtitles.on, None);

        // The user wished for something else before the decoder was open.
        let mut subtitles = Subtitles::default();
        subtitles.add(tracks(false));
        subtitles.choose(Some(0));
        subtitles.choose(Some(2));
        assert!(!subtitles.switched(2, false));
        assert_eq!(subtitles.on, Some(2));

        // Off and on again, before the decoder heard of either.
        let mut subtitles = Subtitles::default();
        subtitles.add(tracks(false));
        subtitles.choose(Some(0));
        subtitles.switched(2, true);
        subtitles.choose(None);
        subtitles.choose(Some(0));
        assert!(subtitles.waits());
        subtitles.switched(2, true);
        assert_eq!(subtitles.chosen, Some(Choice::Track(2)));
        assert!(!subtitles.waits());

        // What a file opens with: the next one in line.
        let mut subtitles = Subtitles::default();
        subtitles.add(tracks(true));
        subtitles.start(true);
        assert_eq!(subtitles.on, Some(0));
        subtitles.switched(2, false);
        assert_eq!(subtitles.on, Some(1));
        subtitles.switched(3, true);
        assert_eq!((subtitles.on, &subtitles.chosen), (Some(1), &None));
    }

    #[test]
    fn a_sound_track_is_remembered_once_it_plays() {
        let sound = |stream| Sound {
            stream,
            name: String::new(),
            format: String::new(),
        };
        let mut sounds = Sounds::new(vec![sound(1), sound(2), sound(3)], Some(1), None);

        assert!(sounds.choose(1));
        assert_eq!(sounds.chosen, None);
        // It cannot be decoded.
        assert!(!sounds.switched(2, Some(1)));
        assert_eq!((sounds.on, sounds.chosen), (Some(0), None));

        // The user chooses again while the decoder tries: only that wish is undone.
        sounds.choose(1);
        sounds.choose(2);
        assert!(!sounds.switched(2, Some(1)));
        assert_eq!((sounds.on, sounds.chosen), (Some(2), None));
        assert!(sounds.switched(3, Some(3)));
        assert_eq!((sounds.on, sounds.chosen), (Some(2), Some(3)));

        // Without a track that can be played, none is on.
        assert_eq!(Sounds::new(vec![sound(1)], None, Some(1)).on, None);
    }

    #[test]
    fn a_language_is_known_by_its_codes_and_its_name() {
        for code in ["fr", "fre", "fra", "FRE", "fr-CA", "French", "french"] {
            assert_eq!(language(code), Some("French"), "{code}");
        }

        for (code, name) in [
            ("chi", "Chinese"),
            ("ta", "Tamil"),
            ("tam", "Tamil"),
            ("fil", "Filipino"),
            ("mac", "Macedonian"),
            ("nb", "Norwegian"),
            ("yue", "Cantonese"),
            ("zh-Hant-TW", "Chinese"),
            ("es-419", "Spanish"),
            ("pt_BR", "Portuguese"),
        ] {
            assert_eq!(language(code), Some(name), "{code}");
        }

        for code in [
            "und",
            "",
            "-",
            "xx",
            "en-anything",
            "en-x",
            "final",
            "2",
            "forced",
        ] {
            assert_eq!(language(code), None, "{code}");
        }
    }

    #[test]
    fn what_was_chosen_comes_first_then_a_flag_then_a_file_beside() {
        let offers = |flagged: usize| {
            let mut subtitles = Subtitles::default();
            subtitles.add([
                stream(2, "", "subrip", flagged == 0),
                stream(3, "", "subrip", flagged == 1),
                stream(4, "", "dvb_teletext", flagged == 2),
            ]);
            file(&mut subtitles, "film.srt");

            subtitles.list
        };
        let none = 9;
        let file = Choice::File("film.srt".into());

        assert_eq!(start(&offers(1), Some(&Choice::Off), true), None);
        assert_eq!(start(&offers(1), Some(&Choice::Track(2)), true), Some(0));
        assert_eq!(start(&offers(1), None, true), Some(1));
        assert_eq!(start(&offers(none), None, true), Some(3));
        assert_eq!(start(&offers(1), Some(&file), true), Some(3));
        // Teletext that is flagged, or that was chosen, cannot be shown.
        assert_eq!(start(&offers(2), None, true), Some(3));
        assert_eq!(start(&offers(1), Some(&Choice::Track(4)), true), Some(1));
        // The files beside the video are not all known yet: a chosen one may still come.
        assert_eq!(start(&offers(1)[..3], Some(&file), false), None);
        assert_eq!(start(&offers(1)[..3], Some(&file), true), Some(1));
        assert_eq!(start(&offers(none)[..3], None, false), None);
    }

    #[test]
    fn a_file_beside_has_the_same_name_or_a_language_more() {
        let video = "My Film.2019.mkv";

        assert_eq!(beside(video, "My Film.2019.srt"), Some("".into()));
        assert_eq!(beside(video, "my film.2019.EN.SRT"), Some("EN".into()));
        assert_eq!(
            beside(video, "My Film.2019.pt-BR.vtt"),
            Some("pt-BR".into())
        );
        assert_eq!(
            beside(video, "My Film.2019.english.ass"),
            Some("english".into())
        );

        assert_eq!(beside(video, "My Film.2019.ta.srt"), Some("ta".into()));
        assert_eq!(beside(video, "My Film.2019.fil.srt"), Some("fil".into()));

        for other in [
            "My Film.2019.en-anything.srt",
            "My Film.srt",
            "My Film.2019 2.srt",
            "My Film.2019.final.srt",
            "My Film.2019.txt",
            "My Film.2019",
            "Other.srt",
        ] {
            assert_eq!(beside(video, other), None, "{other}");
        }

        assert!(is_subtitle_file(Path::new("a.VTT")) && !is_subtitle_file(Path::new("a.sub")));
    }
}
