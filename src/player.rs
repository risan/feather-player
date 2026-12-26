//! One opened file: the thread that decodes it, the thread that plays its sound and keeps time, and
//! the state that they share with the window and the renderer.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::audio;
use crate::media::{Info, Media, Next, Picture, Skip, Sought, SoundFormat, Stop, Tags, Track};
use crate::memory::{self, Choice};
use crate::playlist::same_path;
use crate::subtitle::{self, Cues, Text};
use crate::sys::{self, Com, Event, SECOND};
use crate::tracks::{self, Described, Sound, Sounds, Source, Subtitles};

/// Decoded pictures that wait for their time.
const PICTURES: usize = 3;
/// Decoded sound that waits for the sound card.
const SOUND_SECONDS: f64 = 0.5;
/// Sound needed before playback starts.
const PREROLL_SECONDS: f64 = 0.2;
/// A difference of timestamps below this is jitter and not a gap or an overlap.
const SOUND_TOLERANCE: f64 = 0.02;
/// How far a seek target may be before the start of the picture that is meant.
const TIME_TOLERANCE: f64 = 0.001;
/// How long closing a file waits for its threads. One that is stuck in a read is left behind.
const JOIN_LIMIT: Duration = Duration::from_millis(400);
/// A decoder this far behind the sound leaves out what no other picture needs.
const LATE: f64 = 0.1;
/// And this far behind, all but the key pictures.
const VERY_LATE: f64 = 0.5;
/// How long a subtitle stays when its file does not say.
const SUBTITLE_SECONDS: f64 = 5.0;
/// The subtitle files beside a video that are offered.
const BESIDE: usize = 16;
/// Subtitle files of one playback that are read at a time: each read holds a whole file.
const READS: u32 = 2;
/// Packets of subtitles that one round of the decoder makes into cues.
const SUBTITLE_BATCH: usize = 32;
/// Subtitles that are shown early are read this long before they are due.
const SUBTITLE_LEAD: f64 = 1.0;

const DAMAGED: &str = "Parts of this file are damaged";
const SOUND_FAILED: &str = "The sound cannot be played";
const PICTURE_FAILED: &str = "The picture cannot be played";
const CANNOT_JUMP: &str = "This file cannot jump to another position";
const OTHER_SOUND_FAILED: &str = "This sound track cannot be played";

/// The position in the file at a moment, and whether it moves.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub time: f64,
    pub at: i64,
    pub running: bool,
    /// Seconds of the file that pass in a second.
    pub speed: f64,
}

impl Clock {
    pub fn stopped(time: f64) -> Self {
        Clock {
            time,
            at: 0,
            running: false,
            speed: 1.0,
        }
    }

    pub fn at(&self, moment: i64) -> f64 {
        if !self.running {
            return self.time;
        }

        self.time + (moment - self.at) as f64 / SECOND * self.speed
    }
}

/// A stretch of the sound ring. Silence takes no memory, however long it is.
enum Piece {
    Silence(u64),
    Samples(VecDeque<f32>),
}

/// Sound between the decoder and the sound card. It is one unbroken stretch of the file, so the time
/// of each frame follows from the time of the first.
pub struct SoundRing {
    /// The sound is stretched: each frame covers this many frames' worth of the file.
    pub speed: f64,
    pieces: VecDeque<Piece>,
    frames: u64,
    pub front_time: f64,
    pub format: SoundFormat,
}

impl SoundRing {
    pub fn new(format: SoundFormat) -> Self {
        SoundRing {
            speed: 1.0,
            pieces: VecDeque::new(),
            frames: 0,
            front_time: 0.0,
            format,
        }
    }

    fn channels(&self) -> usize {
        usize::from(self.format.channels)
    }

    pub fn reset(&mut self, time: f64) {
        self.pieces.clear();
        self.frames = 0;
        self.front_time = time;
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Seconds of the file that `frames` of this sound cover.
    pub fn span(&self, frames: u64) -> f64 {
        frames as f64 / f64::from(self.format.rate) * self.speed
    }

    pub fn seconds(&self) -> f64 {
        self.span(self.frames)
    }

    /// Adds sound that starts at `time`: fills a gap with silence and drops an overlap.
    pub fn push(&mut self, time: f64, samples: &[f32]) {
        let gap = time - (self.front_time + self.seconds());
        let mut skip = 0;

        // Frames of this sound in a second of the file.
        let rate = f64::from(self.format.rate) / self.speed;

        if gap > SOUND_TOLERANCE {
            let silence = (gap * rate).round() as u64;
            self.pieces.push_back(Piece::Silence(silence));
            self.frames += silence;
        } else if gap < -SOUND_TOLERANCE {
            let early = (-gap * rate).round() as usize * self.channels();
            skip = early.min(samples.len());
        }

        let samples = &samples[skip..];
        self.frames += (samples.len() / self.channels()) as u64;

        match self.pieces.back_mut() {
            Some(Piece::Samples(last)) => last.extend(samples),
            _ => self
                .pieces
                .push_back(Piece::Samples(samples.iter().copied().collect())),
        }
    }

    /// Fills the start of `out` and returns the number of frames.
    pub fn pop(&mut self, out: &mut [f32]) -> usize {
        let channels = self.channels();
        let room = out.len() / channels;
        let mut done = 0;

        while done < room {
            let target = &mut out[done * channels..room * channels];
            let (taken, used_up) = match self.pieces.front_mut() {
                Some(Piece::Silence(left)) => {
                    let taken = ((room - done) as u64).min(*left);
                    *left -= taken;
                    target[..taken as usize * channels].fill(0.0);

                    (taken as usize, *left == 0)
                }
                Some(Piece::Samples(samples)) => {
                    let count = target.len().min(samples.len());

                    for (target, sample) in target.iter_mut().zip(samples.drain(..count)) {
                        *target = sample;
                    }

                    (count / channels, samples.is_empty())
                }
                None => break,
            };
            done += taken;

            // The last piece stays, so that its memory is used again.
            if used_up && self.pieces.len() > 1 {
                self.pieces.pop_front();
            } else if taken == 0 {
                break;
            }
        }

        self.frames -= done as u64;
        self.front_time += self.span(done as u64);

        done
    }
}

/// Chooses the pictures to show after a seek: the one that covers the target, and what follows it.
struct Preroll<T> {
    target: f64,
    /// The latest picture that starts at or before the target.
    before: Option<T>,
}

impl<T> Preroll<T> {
    fn new(target: f64) -> Self {
        Preroll {
            target,
            before: None,
        }
    }

    /// Takes the next decoded picture, which starts at `time`.
    fn add(&mut self, time: f64, picture: T, ready: &mut VecDeque<T>) {
        if time <= self.target + TIME_TOLERANCE {
            self.before = Some(picture);
            return;
        }

        ready.extend(self.before.take());
        ready.push_back(picture);
    }

    /// No later picture comes for now: the file ended, or its sound has to be read first.
    fn flush(&mut self, ready: &mut VecDeque<T>) {
        ready.extend(self.before.take());
    }
}

/// A picture that reached the screen, and where the sound was at that moment.
#[derive(Clone, Copy)]
pub struct Shown {
    pub at: i64,
    pub picture: f64,
    pub duration: f64,
    /// For the first picture after a seek or after opening: the target of that seek.
    pub first: Option<f64>,
    pub sound: f64,
    /// Seconds of the file that passed in a second.
    pub speed: f64,
    /// Whether `at` is the display's own report, not an estimate.
    pub from_display: bool,
    /// Whether a report of the display proves that it was on the screen.
    pub on_screen: bool,
}

pub struct State {
    pub quit: bool,
    /// Counts seeks. What was decoded for an older number is thrown away.
    pub serial: u64,
    pub seek: Option<f64>,
    /// Where the latest seek goes.
    pub target: f64,
    /// Where playback really was last: the place to go back to when a seek fails.
    resume: f64,
    stop: Stop,
    pub paused: bool,
    pub speed: f64,
    /// The time of the picture on the screen.
    pub picture_time: f64,
    /// Steps to the next picture that wait to be shown.
    pub step: u32,
    /// The picture moved on without the sound, which has to follow before playback goes on.
    pub stepped: bool,
    pub volume: f32,
    pub muted: bool,
    /// What the sound thread last multiplied the samples by.
    pub gain: f32,
    pub info: Option<Info>,
    pub tags: Arc<Tags>,
    /// The cover, scaled to `Settings::cover_size`.
    pub cover: Option<Arc<Vec<u8>>>,
    /// The graphics card decodes the picture.
    pub hardware: bool,
    pub pictures: VecDeque<Picture>,
    pub sound: SoundRing,
    pub clock: Clock,
    pub video_done: bool,
    pub audio_done: bool,
    video_blocked: bool,
    pub audio_blocked: bool,
    /// The first picture after the latest seek, or after opening, is on the screen.
    pub picture_visible: bool,
    /// Enough is decoded to start the clock.
    pub ready: bool,
    pub ended: bool,
    /// It ended long before the length that the file claims.
    pub cut_short: bool,
    /// Seconds of the file that passed as made-up silence, because its sound had run out.
    pub unheard: f64,
    /// The latest moment of the file that was decoded.
    pub end_time: f64,
    /// What is wrong with the file, to show to the user.
    pub message: Option<String>,
    /// The message that reached the screen.
    pub presented: Option<String>,
    /// A stream stopped for good while the file played.
    pub stream_failed: bool,
    /// Sound of the file went nowhere, for want of a sound card.
    pub silent: bool,
    /// Nothing can be played.
    pub failed: bool,
    /// Pictures that reached the screen. Kept only for the self test.
    pub shown: Option<Vec<Shown>>,
    pub dropped: u32,
    pub underruns: u32,
    pub sounds: Sounds,
    pub subtitles: Subtitles,
    /// Counts what became known about the tracks, for the window to draw its menu again.
    pub changes: u64,
    /// Something to tell the user once.
    pub notice: Option<&'static str>,
    /// Where the file went on from, to tell the user once.
    pub resumed: Option<f64>,
    /// The file that was to be opened is not there.
    pub missing: bool,
    /// The file has a picture, and there was no graphics card for one. It has to be opened again.
    pub needs_card: bool,
}

impl State {
    fn new(settings: &Settings, stop: Stop) -> State {
        State {
            quit: false,
            serial: 0,
            seek: None,
            target: 0.0,
            resume: 0.0,
            stop,
            paused: false,
            speed: settings.speed,
            picture_time: 0.0,
            step: 0,
            stepped: false,
            volume: settings.volume,
            muted: settings.muted,
            gain: 0.0,
            info: None,
            tags: Arc::default(),
            cover: None,
            hardware: false,
            pictures: VecDeque::new(),
            // Replaced by the device's format when the file is open.
            sound: SoundRing::new(SoundFormat {
                rate: 48000,
                channels: 2,
                channel_mask: 0,
            }),
            clock: Clock::stopped(0.0),
            video_done: false,
            audio_done: false,
            video_blocked: false,
            audio_blocked: false,
            picture_visible: false,
            ready: false,
            ended: false,
            cut_short: false,
            unheard: 0.0,
            end_time: 0.0,
            message: None,
            presented: None,
            stream_failed: false,
            silent: false,
            failed: false,
            shown: settings.record.then(Vec::new),
            dropped: 0,
            underruns: 0,
            sounds: Sounds::default(),
            subtitles: Subtitles::default(),
            changes: 0,
            notice: None,
            resumed: None,
            missing: false,
            needs_card: false,
        }
    }

    /// The subtitles of this moment, the one that started first at the top.
    pub fn said(&self) -> Vec<Arc<Text>> {
        let on = self.subtitles.on.and_then(|on| self.subtitles.list.get(on));

        on.map_or_else(Vec::new, |subtitle| {
            subtitle.cues.at(self.position() - self.subtitles.offset)
        })
    }

    /// How far the file has to be read for its subtitles, when they are shown earlier than it
    /// says.
    fn subtitles_wanted_until(&self) -> Option<f64> {
        let on = self.subtitles.on.and_then(|on| self.subtitles.list.get(on));
        let in_the_file = on.is_some_and(|one| matches!(one.source, Source::Stream(_)));

        (self.subtitles.offset < 0.0 && in_the_file)
            .then(|| self.position() - self.subtitles.offset + SUBTITLE_LEAD)
    }

    /// A state that records what is shown, without a file or threads.
    #[cfg(test)]
    pub fn for_tests() -> State {
        let settings = Settings {
            volume: 1.0,
            muted: true,
            speed: 1.0,
            cover_size: 0,
            record: true,
            resume: None,
            sound: None,
            subtitle: None,
            slow: Duration::ZERO,
        };

        State::new(&settings, Stop::default())
    }

    /// Position to show to the user.
    pub fn position(&self) -> f64 {
        let position = self.clock.at(sys::now()).max(0.0);

        match self.info.and_then(|info| info.duration) {
            Some(duration) => position.min(duration),
            None => position,
        }
    }

    /// Whether the file played to its own end, without a stream that stopped or a cut.
    pub fn completed(&self) -> bool {
        self.ended && !self.stream_failed && !self.cut_short
    }

    /// A seek that the user asked for. It stops short of the end, so that something is left to play.
    pub fn seek_to(&mut self, target: f64) {
        let target = match self.info.and_then(|info| info.duration) {
            Some(duration) => target.min(duration - 0.1),
            None => target,
        };
        self.go_to(target);
    }

    /// Goes to a place in the file, also to its very end.
    fn go_to(&mut self, target: f64) {
        let target = match self.info.and_then(|info| info.duration) {
            Some(duration) => target.min(duration),
            None => target,
        }
        .max(0.0);

        // Before playback has started again, the clock only shows where an earlier seek wanted to go.
        if self.ready {
            self.resume = self.clock.at(sys::now()).max(0.0);
        }

        self.restart_at(target);
        self.seek = Some(target);
        self.stop.set_seek_pending(true);
    }

    /// Throws away what is decoded, to go on at `target`.
    fn restart_at(&mut self, target: f64) {
        self.serial += 1;
        self.target = target;
        self.pictures.clear();
        self.sound.reset(target);
        self.sound.speed = self.speed;
        self.clock = Clock::stopped(target);
        self.step = 0;
        self.stepped = false;
        self.cut_short = false;
        self.video_done = false;
        self.audio_done = false;
        self.video_blocked = false;
        self.audio_blocked = false;
        self.picture_visible = false;
        self.ready = false;
        self.ended = false;
    }

    /// The file could not go where it was asked to, and is read from its start again. Playback
    /// stays where it was, and what comes before that place is skipped. Returns that place.
    fn seek_failed(&mut self) -> f64 {
        let back = self.resume;

        if (self.target - back).abs() > 1.0 {
            self.message = Some(CANNOT_JUMP.into());
        }

        self.restart_at(back);

        back
    }

    pub fn toggle_pause(&mut self) {
        // At the end, play means play again.
        if self.ended {
            self.seek_to(0.0);
            self.paused = false;
            return;
        }

        self.paused = !self.paused;

        if self.paused {
            self.clock = Clock::stopped(self.clock.at(sys::now()));
            return;
        }

        self.step = 0;

        if self.stepped {
            self.go_to(self.picture_time);
        }
    }

    /// Plays at another speed from the current position on. A file at its end stays there.
    pub fn set_speed(&mut self, speed: f64) {
        if self.speed == speed {
            return;
        }

        self.speed = speed;

        if !self.ended {
            self.go_to(self.position());
        }
    }

    /// Shows the picture after or before the one on the screen, while paused.
    pub fn step(&mut self, forward: bool) {
        let Some(info) = self.info.filter(|info| info.has_video) else {
            return;
        };

        if !self.paused || self.ended {
            return;
        }

        if forward {
            self.step += 1;
        } else if self.picture_visible || self.stepped {
            // The middle of the picture before. After a step forward that is not the seek's.
            self.go_to(self.picture_time - info.frame_duration / 2.0);
        } else {
            // The last step back is not on the screen yet: one more from where it goes.
            self.go_to(self.target - info.frame_duration);
        }
    }

    fn update_ready(&mut self) {
        let Some(info) = self.info else {
            return;
        };
        // The pictures right after the start must not wait for the decoder.
        let video = !info.has_video
            || self.pictures.len() >= PICTURES
            || self.video_done
            || self.video_blocked;
        let audio = !info.has_audio
            || self.sound.seconds() >= PREROLL_SECONDS
            || self.audio_done
            || self.audio_blocked;

        self.ready |= video && audio;
    }
}

/// The turns to read a subtitle file.
#[derive(Default)]
struct Reads {
    running: Mutex<u32>,
    freed: Condvar,
}

impl Reads {
    /// Waits for a turn, and runs `read` in it.
    fn run<T>(&self, read: impl FnOnce() -> T) -> T {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let mut running = self
            .freed
            .wait_while(running, |running| *running >= READS)
            .unwrap_or_else(PoisonError::into_inner);
        *running += 1;
        drop(running);

        let result = read();
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.freed.notify_one();

        result
    }
}

pub struct Shared {
    state: Mutex<State>,
    reads: Arc<Reads>,
    pub decode_wake: Event,
    pub audio_wake: Event,
    pub render_wake: Arc<Event>,
}

impl Shared {
    pub fn state(&self) -> MutexGuard<'_, State> {
        // A thread that panicked must not take the window down with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake_all(&self) {
        self.decode_wake.set();
        self.audio_wake.set();
        self.render_wake.set();
    }
}

struct Device(ID3D11Device);

// SAFETY: a D3D11 device is free threaded, and multithread protection is on for its context.
unsafe impl Send for Device {}

pub struct Settings {
    pub volume: f32,
    pub muted: bool,
    pub speed: f64,
    /// The side in pixels of the square that a cover is shown in.
    pub cover_size: u32,
    /// Keep a record of the shown pictures, for the self test.
    pub record: bool,
    /// What is remembered of this file: where to go on, and the tracks that were chosen.
    pub resume: Option<f64>,
    pub sound: Option<i32>,
    pub subtitle: Option<Choice>,
    /// Makes the picture decoder this much slower, for the self test.
    pub slow: Duration,
}

/// Playback of one file. Dropping it stops its threads.
pub struct Session {
    pub shared: Arc<Shared>,
    pub path: PathBuf,
    stop: Stop,
    threads: Vec<JoinHandle<()>>,
}

impl Session {
    /// `device` is the graphics card, or None for a file that should have no picture.
    pub fn start(
        path: &Path,
        device: Option<&ID3D11Device>,
        render_wake: Arc<Event>,
        settings: Settings,
    ) -> windows::core::Result<Session> {
        let stop = Stop::default();
        let shared = Arc::new(Shared {
            state: Mutex::new(State::new(&settings, stop.clone())),
            reads: Arc::default(),
            decode_wake: Event::new()?,
            audio_wake: Event::new()?,
            render_wake,
        });

        let decoder = shared.clone();
        let device = device.cloned().map(Device);
        let file = path.to_path_buf();
        let decoder_stop = stop.clone();
        let decode = std::thread::spawn(move || {
            let device = device;
            let device = device.map(|device| device.0);
            decode_file(&decoder, &file, device, &decoder_stop, &settings);
        });
        let player = shared.clone();
        let play = std::thread::spawn(move || audio::run(&player));

        Ok(Session {
            shared,
            path: path.to_path_buf(),
            stop,
            threads: vec![decode, play],
        })
    }

    pub fn toggle_pause(&self) {
        self.shared.state().toggle_pause();
        self.shared.wake_all();
    }

    pub fn seek_to(&self, target: f64) {
        self.shared.state().seek_to(target);
        self.shared.wake_all();
    }

    pub fn seek_by(&self, seconds: f64) {
        let mut state = self.shared.state();
        let target = state.position() + seconds;
        state.seek_to(target);
        drop(state);
        self.shared.wake_all();
    }

    pub fn set_speed(&self, speed: f64) {
        self.shared.state().set_speed(speed);
        self.shared.wake_all();
    }

    pub fn step(&self, forward: bool) {
        self.shared.state().step(forward);
        self.shared.wake_all();
    }

    /// Takes back a replay: the file goes to its end again, and ends there.
    pub fn back_to_end(&self, end: f64) {
        let mut state = self.shared.state();
        state.paused = false;
        state.go_to(end);
        drop(state);
        self.shared.wake_all();
    }

    /// Goes on with another sound track, at the same place.
    pub fn choose_sound(&self, index: usize) {
        let mut state = self.shared.state();

        if state.sounds.choose(index) && !state.ended {
            let position = state.position();
            state.go_to(position);
        }

        drop(state);
        self.shared.wake_all();
    }

    /// Shows a subtitle track, or none.
    pub fn choose_subtitle(&self, index: Option<usize>) {
        let mut state = self.shared.state();
        state.subtitles.choose(index);
        let wanted = state.subtitles.to_read();
        drop(state);

        if wanted.is_some() {
            let shared = Arc::downgrade(&self.shared);
            let reads = self.shared.reads.clone();
            std::thread::spawn(move || read_subtitle(&shared, &reads, wanted));
        }

        self.shared.wake_all();
    }

    /// Reads a subtitle file that the user chose or dropped, and shows it, unless the user chose
    /// something else by the time it is read.
    pub fn open_subtitle(&self, path: PathBuf) {
        let asked = {
            let mut state = self.shared.state();
            state.subtitles.asked += 1;

            state.subtitles.asked
        };
        // A read can hang on a network, and must keep nothing of the playback.
        let shared = Arc::downgrade(&self.shared);
        let reads = self.shared.reads.clone();
        let video = self.path.clone();

        std::thread::spawn(move || {
            let read = reads.run(|| subtitle::read(&path));
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let mut state = shared.state();

            match read {
                Ok(cues) => {
                    let index = add_file(&mut state.subtitles, &video, &path);
                    state.subtitles.opened(index, asked, cues);
                }
                Err(why) => state.notice = Some(why),
            }

            state.changes += 1;
            drop(state);
            shared.wake_all();
        });
    }

    /// Shows the subtitles this many seconds later, and returns how much later that makes them.
    pub fn shift_subtitles(&self, seconds: f64) -> f64 {
        let mut state = self.shared.state();
        // In tenths, so that many steps add up to none again.
        let offset = ((state.subtitles.offset + seconds) * 10.0).round() / 10.0;
        state.subtitles.offset = offset;
        drop(state);
        self.shared.wake_all();

        offset
    }

    pub fn set_volume(&self, volume: f32, muted: bool) {
        let mut state = self.shared.state();
        state.volume = volume;
        state.muted = muted;
        drop(state);
        self.shared.wake_all();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.quit();
        self.shared.state().quit = true;
        self.shared.wake_all();
        let limit = Instant::now() + JOIN_LIMIT;

        for thread in self.threads.drain(..) {
            while !thread.is_finished() && Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(1));
            }

            // A read that hangs, such as from a lost network share, cannot be cut short. Its thread
            // ends by itself when the read returns, and must not hold the window until then.
            if thread.is_finished() {
                // A thread that panicked has nothing left to stop.
                thread.join().ok();
            }
        }

        // The renderer may still hold this state, but not the surfaces of the decoder.
        self.shared.state().pictures.clear();
    }
}

enum Wanted {
    Sound,
    Picture,
    Nothing,
}

fn wanted(state: &State, info: Info) -> Wanted {
    let sound = info.has_audio
        && !state.audio_done
        && !state.audio_blocked
        && state.sound.seconds() < SOUND_SECONDS;
    let picture = info.has_video
        && !state.video_done
        && !state.video_blocked
        && state.pictures.len() < PICTURES;
    // A decoder that cannot keep up always has room for a picture, and must not starve the sound.
    let starving = state.clock.running && state.sound.seconds() < PREROLL_SECONDS;

    if sound
        && (!picture
            || starving
            || state.sound.seconds() / SOUND_SECONDS
                <= state.pictures.len() as f64 / PICTURES as f64)
    {
        Wanted::Sound
    } else if picture {
        Wanted::Picture
    } else {
        Wanted::Nothing
    }
}

fn describe(track: &Track) -> Described {
    Described {
        language: track.language.clone(),
        title: track.title.clone(),
        codec: track.codec.clone(),
        channels: track.channels,
    }
}

fn fail(shared: &Shared, message: String) {
    let mut state = shared.state();
    state.message = Some(message);
    state.failed = true;
    drop(state);
    shared.wake_all();
}

/// How much the picture decoder leaves out, when its last picture came `lag` seconds after its
/// time. Only a key picture can start again after all the others were left out.
fn skipping(now: Skip, lag: f64, key: bool) -> Skip {
    if lag > VERY_LATE || now == Skip::NonKey && !(key && lag < LATE) {
        Skip::NonKey
    } else if lag > LATE {
        Skip::NonReference
    } else if lag < 0.0 || now == Skip::NonKey {
        Skip::Nothing
    } else {
        now
    }
}

/// A subtitle file as a track: named by its language, or else by its own name.
fn describe_file(video: &Path, file: &Path) -> Described {
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let own = name(file);
    let language = tracks::beside(&name(video), &own).unwrap_or_else(|| {
        // Such as "Something else.fr.srt".
        let stem = own.rsplit_once('.').map_or("", |(stem, _)| stem);
        let code = stem.rsplit_once('.').map_or("", |(_, code)| code);

        tracks::language(code).map_or(String::new(), |_| code.into())
    });

    Described {
        title: if language.is_empty() {
            own.clone()
        } else {
            String::new()
        },
        language,
        codec: file
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .unwrap_or_default(),
        channels: 0,
    }
}

/// The place of this file among the tracks, where it is added if it is new.
fn add_file(subtitles: &mut Subtitles, video: &Path, file: &Path) -> usize {
    let source = Source::File(file.into());

    if let Some(index) = subtitles.find(&source) {
        return index;
    }

    subtitles.add(source, describe_file(video, file), true, false);

    subtitles.list.len() - 1
}

/// Reads the file that a track is waiting for. One that cannot be read stays, dimmed, and at the
/// start the next in line is read.
fn read_subtitle(shared: &Weak<Shared>, reads: &Reads, mut wanted: Option<(PathBuf, u64)>) {
    while let Some((path, request)) = wanted.take() {
        let read: Option<Result<Cues, &str>> = reads.run(|| {
            // It can have waited for its turn, and be wanted no more.
            let now = shared.upgrade()?.state().subtitles.to_read();

            (now == Some((path.clone(), request))).then(|| subtitle::read(&path))
        });
        let (Some(read), Some(shared)) = (read, shared.upgrade()) else {
            return;
        };
        let mut state = shared.state();
        let Some(index) = state.subtitles.find(&Source::File(path)) else {
            return;
        };

        if let Some(why) = state.subtitles.read(index, request, read) {
            state.notice = Some(why);
            wanted = state.subtitles.to_read().filter(|_| request == 0);
        }

        state.changes += 1;
        drop(state);
        shared.wake_all();
    }
}

/// The subtitle files with the video's name in its folder, the one without a language first.
fn files_beside(video: &Path) -> Vec<PathBuf> {
    let (Some(folder), Some(name)) = (video.parent(), video.file_name().and_then(|n| n.to_str()))
    else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let language = tracks::beside(name, entry.file_name().to_str()?)?;

            Some((language.to_lowercase(), entry.path()))
        })
        .collect();
    found.sort();
    found.truncate(BESIDE);

    found.into_iter().map(|(_, path)| path).collect()
}

/// Looks for subtitle files beside the video. The folder can be on a network, so this has a thread
/// of its own, and the file plays meanwhile.
fn find_subtitles(shared: &Weak<Shared>, reads: &Reads, video: &Path) {
    let mut files = files_beside(video);
    let Some(strong) = shared.upgrade() else {
        return;
    };
    let chosen = match &strong.state().subtitles.chosen {
        Some(Choice::File(path)) => Some(path.clone()),
        _ => None,
    };

    // A file that the user chose for this video before can be anywhere.
    if let Some(path) =
        chosen.filter(|path| !files.iter().any(|file| same_path(file, path)) && path.is_file())
    {
        files.push(path);
    }

    let mut state = strong.state();

    for file in &files {
        add_file(&mut state.subtitles, video, file);
    }

    state.subtitles.start(true);
    let wanted = state.subtitles.to_read();
    state.changes += 1;
    drop(state);
    strong.wake_all();
    drop(strong);

    read_subtitle(shared, reads, wanted);
}

/// A cue of a stream of the file: the stream, when it starts and ends, and what it says.
type Heard = (i32, f64, f64, Text);

/// The next cues that the file gave, and whether more of them wait. Their text is untrusted and
/// can take a while, so this runs without the state's lock.
fn heard(media: &mut Media, tracks: &[Track]) -> (Vec<Heard>, bool) {
    let mut cues = Vec::new();

    for _ in 0..SUBTITLE_BATCH {
        let Some(read) = media.next_subtitle() else {
            return (cues, false);
        };
        let track = tracks.iter().find(|track| track.stream == read.stream);
        let Some(text) = track.and_then(|track| subtitle::packet(&track.codec, read.data)) else {
            continue;
        };
        let duration = match read.duration {
            duration if duration > 0.0 => duration,
            _ => SUBTITLE_SECONDS,
        };
        cues.push((read.stream, read.time, read.time + duration, text));
    }

    (cues, true)
}

struct Opened {
    media: Media,
    info: Info,
    format: SoundFormat,
    hardware: bool,
    message: Option<&'static str>,
    tracks: Vec<Track>,
}

/// Opens the file and the decoders that it needs. A stream that cannot be decoded is left out.
/// Returns None when the file has a picture and there is no device for it.
fn open(
    path: &Path,
    device: Option<&ID3D11Device>,
    stop: &Stop,
    sound: Option<i32>,
) -> Result<Option<Opened>, String> {
    let (mut media, mut info) = Media::open(path, stop)?;

    if info.has_video && device.is_none() {
        return Ok(None);
    }

    let format = audio::default_format();
    let mut hardware = false;
    let mut message = None;
    let tracks = media.tracks();

    if let Some(stream) = sound.filter(|_| info.has_audio) {
        media.select_sound(stream);
    }

    // A track that cannot be decoded leaves the others.
    if info.has_audio
        && !media.open_audio(format)
        && !tracks
            .iter()
            .any(|track| track.sound && media.select_sound(track.stream))
    {
        info.has_audio = false;
        message = Some(SOUND_FAILED);
    }

    if info.has_video {
        // Before the first packet is read, so that none of theirs is lost.
        media.read_subtitles();

        match media.open_video(device) {
            Some(on_the_card) => hardware = on_the_card,
            None => {
                info.has_video = false;
                message = Some(PICTURE_FAILED);
            }
        }
    }

    if !info.has_video && !info.has_audio {
        return Err("No decoder can play this file".into());
    }

    Ok(Some(Opened {
        media,
        info,
        format,
        hardware,
        message,
        tracks,
    }))
}

fn decode_file(
    shared: &Arc<Shared>,
    path: &Path,
    device: Option<ID3D11Device>,
    stop: &Stop,
    settings: &Settings,
) {
    // The sound format is asked through COM. Declared first, so that it is left last.
    let _com = Com::new();

    let Opened {
        mut media,
        mut info,
        format,
        hardware,
        message,
        tracks,
    } = match open(path, device.as_ref(), stop, settings.sound) {
        Ok(Some(opened)) => opened,
        Ok(None) => {
            let mut state = shared.state();
            state.needs_card = true;
            state.changes += 1;
            drop(state);

            return shared.wake_all();
        }
        Err(message) => {
            if matches!(path.try_exists(), Ok(false)) {
                shared.state().missing = true;
            }

            return fail(shared, message);
        }
    };

    // The decoder of a picture holds the device itself. Music must not keep the graphics driver.
    drop(device);

    let sounds: Vec<&Track> = tracks.iter().filter(|track| track.sound).collect();
    let described: Vec<Described> = sounds.iter().map(|track| describe(track)).collect();
    let playing = media.sound_stream().filter(|_| info.has_audio);
    let on = sounds
        .iter()
        .position(|track| Some(track.stream) == playing);
    let mut tags = media.tags();

    if let Some(on) = on {
        tags.format = sounds[on].format.clone();
    }

    let cover = (!info.has_video)
        .then(|| media.cover(settings.cover_size))
        .flatten()
        .map(Arc::new);

    {
        let mut state = shared.state();
        let position = state.clock.time;
        state.sound = SoundRing::new(format);
        state.sound.reset(position);
        state.sound.speed = state.speed;
        media.set_speed(state.speed);
        state.tags = Arc::new(tags);
        state.cover = cover;
        state.info = Some(info);
        state.hardware = hardware;
        state.message = message.map(String::from);
        let list = sounds
            .iter()
            .zip(tracks::names(&described))
            .map(|(track, name)| Sound {
                stream: track.stream,
                name,
                format: track.format.clone(),
            })
            .collect();
        state.sounds = Sounds::new(list, playing, settings.sound);
        state.subtitles.chosen.clone_from(&settings.subtitle);

        if info.has_video {
            for track in tracks.iter().filter(|track| !track.sound) {
                let source = Source::Stream(track.stream);
                state
                    .subtitles
                    .add(source, describe(track), track.text, track.flagged);
            }

            state.subtitles.start(false);
        }

        // Not when the user has asked for another place since the file was chosen.
        let resume = settings
            .resume
            .and_then(|at| memory::worth_resuming(at, info.duration))
            .filter(|_| state.serial == 0);

        if let Some(at) = resume {
            state.go_to(at);
            state.resumed = Some(at);
        }
    }

    shared.wake_all();

    if info.has_video {
        let reads = shared.reads.clone();
        let shared = Arc::downgrade(shared);
        let video = path.to_path_buf();
        std::thread::spawn(move || find_subtitles(&shared, &reads, &video));
    }

    let mut preroll = Preroll::new(0.0);
    let mut skip = Skip::Nothing;
    // Subtitles wait to be taken, or are still to be read ahead.
    let mut more = false;

    loop {
        let (serial, seek, speed, sound, next, until) = {
            let mut state = shared.state();

            if state.quit {
                return;
            }

            let seek = state.seek.take();

            if seek.is_some() {
                stop.set_seek_pending(false);
            }

            (
                state.serial,
                seek,
                state.speed,
                state.sounds.stream(),
                wanted(&state, info),
                state.subtitles_wanted_until(),
            )
        };

        if let Some(target) = seek {
            if let Some(stream) = sound.filter(|stream| media.sound_stream() != Some(*stream)) {
                media.select_sound(stream);
                let playing = media.sound_stream();
                let mut state = shared.state();

                if !state.sounds.switched(stream, playing) {
                    state.notice = Some(OTHER_SOUND_FAILED);
                } else if let Some(sound) = state.sounds.playing {
                    let mut tags = (*state.tags).clone();
                    tags.format.clone_from(&state.sounds.list[sound].format);
                    state.tags = Arc::new(tags);
                }

                state.changes += 1;
            }

            media.set_speed(speed);
            let sought = media.seek(target);
            preroll = Preroll::new(target);
            skip = Skip::Nothing;

            if sought != Sought::There {
                let mut state = shared.state();

                // A newer seek is tried instead.
                if state.serial == serial && !state.quit {
                    if sought == Sought::Lost {
                        drop(state);
                        return fail(shared, "The file cannot be read".into());
                    }

                    preroll = Preroll::new(state.seek_failed());
                    drop(state);
                    shared.wake_all();
                }
            }

            continue;
        }

        match next {
            Wanted::Sound => {
                let result = media.next_sound();
                let mut state = shared.state();

                if state.serial != serial || state.quit {
                    continue;
                }

                match result {
                    Next::Data(sound) => {
                        let frames = sound.samples.len() / usize::from(format.channels);
                        let end = sound.time + state.sound.span(frames as u64);
                        state.end_time = state.end_time.max(end);
                        state.sound.push(sound.time, sound.samples);
                        state.video_blocked = false;
                    }
                    Next::End => {
                        state.audio_done = true;
                        state.video_blocked = false;
                    }
                    Next::Failed => {
                        state.audio_done = true;
                        state.video_blocked = false;
                        state.stream_failed = true;
                        state.message = Some(SOUND_FAILED.into());
                    }
                    Next::Blocked => state.audio_blocked = true,
                    Next::Interrupted => continue,
                }
            }
            Wanted::Picture => {
                let result = media.next_picture();

                if matches!(result, Next::Data(_)) && !settings.slow.is_zero() {
                    std::thread::sleep(settings.slow);
                }

                let mut guard = shared.state();
                let state = &mut *guard;

                if state.serial != serial || state.quit {
                    continue;
                }

                match result {
                    Next::Data(picture) => {
                        let end = picture.time() + picture.duration();
                        state.end_time = state.end_time.max(end);
                        state.audio_blocked = false;

                        if state.clock.running {
                            let lag = state.clock.at(sys::now()) - picture.time();
                            let wanted = skipping(skip, lag, picture.key());

                            if wanted != skip {
                                skip = wanted;
                                media.set_skip(skip);
                            }
                        }

                        preroll.add(picture.time(), picture, &mut state.pictures);
                    }
                    Next::End => {
                        state.video_done = true;
                        state.audio_blocked = false;
                        // A seek past the last picture still shows it.
                        preroll.flush(&mut state.pictures);
                    }
                    Next::Failed => {
                        state.video_done = true;
                        state.audio_blocked = false;
                        state.stream_failed = true;
                        state.message = Some(PICTURE_FAILED.into());
                        preroll.flush(&mut state.pictures);
                    }
                    Next::Blocked => {
                        state.video_blocked = true;
                        preroll.flush(&mut state.pictures);
                    }
                    Next::Interrupted => continue,
                }
            }
            Wanted::Nothing => {
                if !more {
                    shared.decode_wake.wait(Duration::from_millis(100));
                }
            }
        }

        let reading = until.is_some_and(|until| media.read_ahead(until));
        let (cues, waiting) = heard(&mut media, &tracks);
        more = reading || waiting;

        // Nothing to draw anew.
        if matches!(next, Wanted::Nothing) && cues.is_empty() {
            continue;
        }

        let mut state = shared.state();
        let position = state.position() - state.subtitles.offset;

        for (stream, start, end, text) in cues {
            state.subtitles.hear(stream, start, end, text, position);
        }

        if media.damage() > 0 && state.message.is_none() {
            state.message = Some(DAMAGED.into());
        }

        let duration = media.duration();

        if duration != info.duration {
            info.duration = duration;

            if let Some(known) = &mut state.info {
                known.duration = duration;
            }
        }

        state.update_ready();
        drop(state);
        shared.audio_wake.set();
        shared.render_wake.set();
    }
}

// The integration tests use all of it.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../tests/common/pipe.rs"]
mod pipe;

#[cfg(test)]
mod tests {
    use super::pipe::{AT_ONCE, Flow, Pipe};
    use super::*;
    use crate::video::Gpu;

    fn ring(rate: u32, channels: u16) -> SoundRing {
        SoundRing::new(SoundFormat {
            rate,
            channels,
            channel_mask: 0,
        })
    }

    fn take(ring: &mut SoundRing, frames: usize) -> Vec<f32> {
        let mut out = vec![9.0; frames * ring.channels()];
        let taken = ring.pop(&mut out);
        out.truncate(taken * ring.channels());

        out
    }

    /// A paused film of 10 s, 25 pictures a second.
    fn film() -> State {
        let mut state = State::for_tests();
        state.info = Some(Info {
            duration: Some(10.0),
            frame_duration: 0.04,
            has_video: true,
            has_audio: true,
            size: (320, 180),
        });
        state.ready = true;
        state.picture_visible = true;
        state.paused = true;

        state
    }

    #[test]
    fn another_speed_leaves_a_finished_file_on_its_last_picture() {
        let mut state = film();
        state.ended = true;
        state.clock = Clock::stopped(10.0);

        state.set_speed(2.0);

        assert_eq!(
            (state.ended, state.seek, state.clock.time),
            (true, None, 10.0)
        );
        state.toggle_pause();
        assert_eq!((state.seek, state.sound.speed), (Some(0.0), 2.0));
    }

    #[test]
    fn a_step_near_the_end_is_not_held_back_like_a_seek() {
        let mut state = film();
        state.picture_time = 9.96;

        state.step(false);
        assert!((state.target - 9.94).abs() < 1e-9, "{}", state.target);

        // Another one before the first is on the screen.
        state.step(false);
        assert!((state.target - 9.90).abs() < 1e-9, "{}", state.target);

        // Playing on from a picture near the end starts there.
        state.picture_time = 9.96;
        state.stepped = true;
        state.toggle_pause();
        assert_eq!(state.seek, Some(9.96));
    }

    #[test]
    fn a_step_back_goes_from_the_picture_of_a_step_forward() {
        let mut state = film();
        state.seek_to(5.0);
        // The renderer took the next picture before the display reported the first.
        state.picture_time = 5.04;
        state.stepped = true;

        state.step(false);

        assert!((state.target - 5.02).abs() < 1e-9, "{}", state.target);
    }

    #[test]
    fn each_step_forward_counts_and_playing_drops_what_waits() {
        let mut state = film();

        state.step(true);
        state.step(true);
        assert_eq!(state.step, 2);

        state.toggle_pause();
        assert_eq!(state.step, 0);
    }

    #[test]
    fn a_clock_moves_only_while_it_runs() {
        let mut clock = Clock::stopped(3.0);
        assert_eq!(clock.at(50_000_000), 3.0);

        clock.at = 10_000_000;
        clock.running = true;
        assert_eq!(clock.at(30_000_000), 5.0);
    }

    #[test]
    fn a_gap_in_the_sound_becomes_silence() {
        let mut ring = ring(100, 2);
        ring.reset(1.0);
        ring.push(1.5, &[1.0; 20]);

        assert_eq!(ring.frames(), 60);
        let out = take(&mut ring, 51);
        assert_eq!((out[99], out[100]), (0.0, 1.0));
        assert!((ring.front_time - 1.51).abs() < 1e-9);
    }

    /// Sound that starts twelve seconds after the picture, and then a gap of a day.
    #[test]
    fn sound_after_a_long_gap_keeps_its_place() {
        let mut ring = ring(100, 1);
        ring.push(12.0, &[1.0; 10]);

        assert_eq!(take(&mut ring, 1200), vec![0.0; 1200]);
        assert!((ring.front_time - 12.0).abs() < 1e-9);
        assert_eq!(take(&mut ring, 100), vec![1.0; 10]);

        ring.push(86_400.0, &[1.0; 10]);
        assert_eq!(ring.frames(), 8_638_800);
    }

    /// At twice the speed, each frame of stretched sound covers two frames of the file.
    #[test]
    fn stretched_sound_covers_more_of_the_file() {
        let mut ring = ring(100, 1);
        ring.speed = 2.0;
        ring.reset(1.0);
        ring.push(1.0, &[1.0; 10]);

        assert!((ring.seconds() - 0.2).abs() < 1e-9);
        assert_eq!(take(&mut ring, 5), vec![1.0; 5]);
        assert!((ring.front_time - 1.1).abs() < 1e-9);

        // A gap of 0.4 s of the file is 20 frames of this sound.
        ring.push(1.6, &[1.0; 10]);
        assert_eq!(ring.frames(), 5 + 20 + 10);
    }

    /// After a seek into a gap, only what is left of the gap is silent.
    #[test]
    fn a_seek_into_a_gap_waits_for_the_rest_of_it() {
        let mut ring = ring(100, 1);
        ring.reset(11.5);
        ring.push(12.0, &[1.0; 10]);

        assert_eq!(take(&mut ring, 50), vec![0.0; 50]);
        assert_eq!(take(&mut ring, 50), vec![1.0; 10]);
    }

    #[test]
    fn sound_from_before_the_position_is_dropped() {
        let mut ring = ring(100, 2);
        ring.reset(1.0);
        ring.push(0.5, &[1.0; 80]);
        assert_eq!(ring.frames(), 0);

        ring.push(0.9, &[1.0; 40]);
        assert_eq!(ring.frames(), 10);
    }

    #[test]
    fn jitter_in_the_timestamps_is_ignored() {
        let mut ring = ring(1000, 1);
        ring.push(0.0, &[1.0; 100]);
        ring.push(0.101, &[1.0; 100]);
        ring.push(0.199, &[1.0; 100]);

        assert_eq!(ring.frames(), 300);
    }

    /// The pictures that are ready after `times` were decoded.
    fn chosen(target: f64, times: &[f64]) -> Vec<f64> {
        let mut preroll = Preroll::new(target);
        let mut ready = VecDeque::new();

        for &time in times {
            preroll.add(time, time, &mut ready);
        }

        ready.into()
    }

    #[test]
    fn a_seek_shows_the_picture_that_covers_the_target() {
        assert_eq!(chosen(1.0, &[0.9, 0.95, 1.05]), [0.95, 1.05]);
        // A variable frame rate: one picture is held for seconds.
        assert_eq!(chosen(4.0, &[0.0, 0.04, 9.0]), [0.04, 9.0]);
        assert_eq!(chosen(1.0, &[0.967, 1.0, 1.033]), [1.0, 1.033]);
        // A file whose picture starts after its sound.
        assert_eq!(chosen(0.0, &[2.0]), [2.0]);
    }

    #[test]
    fn the_covering_picture_is_shown_when_no_later_one_comes() {
        let mut preroll = Preroll::new(5.0);
        let mut ready = VecDeque::new();
        preroll.add(1.0, 1.0, &mut ready);
        assert!(ready.is_empty());

        preroll.flush(&mut ready);
        assert_eq!(ready, [1.0]);
    }

    #[test]
    fn a_failed_seek_stays_where_playback_was() {
        let mut state = State::for_tests();
        state.ready = true;
        state.clock = Clock::stopped(7.0);

        state.seek_to(30.0);
        // A second seek before playback has started again does not move the place to go back to.
        state.seek_to(40.0);
        assert_eq!(state.clock.time, 40.0);

        state.seek = None;
        assert_eq!(state.seek_failed(), 7.0);
        assert_eq!(
            (state.clock.time, state.target, state.sound.front_time),
            (7.0, 7.0, 7.0)
        );
        assert!(state.seek.is_none(), "it must not be tried again");
        assert_eq!(state.message.as_deref(), Some(CANNOT_JUMP));
    }

    #[test]
    fn the_clock_waits_for_a_full_queue_of_pictures() {
        let gpu = Gpu::new(true).expect("a D3D11 device");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("media/h264_1080p.mkv");
        let (mut media, info) = Media::open(&path, &Stop::default()).unwrap();
        media.open_video(Some(&gpu.device)).expect("a decoder");
        let mut state = State::for_tests();
        state.info = Some(Info {
            has_audio: false,
            ..info
        });

        for number in 1..=PICTURES {
            let Next::Data(picture) = media.next_picture() else {
                panic!("no picture");
            };
            state.pictures.push_back(picture);
            state.update_ready();
            assert_eq!(state.ready, number == PICTURES, "with {number}");
        }
    }

    fn start(path: &Path, video: bool) -> (Session, Gpu) {
        let gpu = Gpu::new(video).expect("a D3D11 device");
        let settings = Settings {
            volume: 0.0,
            muted: true,
            speed: 1.0,
            cover_size: 0,
            record: false,
            resume: None,
            sound: None,
            subtitle: None,
            slow: Duration::ZERO,
        };
        let session = Session::start(
            path,
            video.then_some(&gpu.device),
            Arc::new(Event::new().unwrap()),
            settings,
        )
        .unwrap();

        (session, gpu)
    }

    /// Closes on another thread, so that a close that hangs fails the test and does not hang it.
    fn close_in_time(session: Session) {
        let (done, closed) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let started = Instant::now();
            drop(session);
            done.send(started.elapsed())
        });

        let took = closed
            .recv_timeout(Duration::from_secs(5))
            .expect("closing hangs");
        assert!(took < Duration::from_millis(500), "{took:?}");
    }

    fn wait_until(session: &Session, what: fn(&State) -> bool) {
        let limit = Instant::now() + Duration::from_secs(10);

        while !what(&session.shared.state()) {
            assert!(Instant::now() < limit, "it never happens");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// No renderer runs here, so no picture ever reaches a screen, and only the limit on the wait
    /// starts the sound.
    #[test]
    fn the_sound_waits_for_the_first_picture_to_be_on_screen() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("media/sync_1080p.mkv");
        let (session, _gpu) = start(&path, true);
        wait_until(&session, |state| state.ready);
        let ready = Instant::now();
        wait_until(&session, |state| state.clock.running);

        assert!(ready.elapsed() >= Duration::from_millis(150));
    }

    #[test]
    fn a_picture_without_a_card_for_it_asks_for_one() {
        let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("media");
        let (session, _gpu) = start(&media.join("sync_1080p.mkv"), false);
        wait_until(&session, |state| state.needs_card);
        assert!(session.shared.state().info.is_none());

        let (session, _gpu) = start(&media.join("music.flac"), false);
        wait_until(&session, |state| state.info.is_some());
        assert!(!session.shared.state().needs_card);
    }

    #[test]
    fn closing_does_not_wait_for_a_read_that_hangs() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("media/sync_1080p.mkv");
        let data = std::fs::read(path).unwrap();
        let flow = Flow {
            hang: true,
            ..AT_ONCE
        };
        let pipe = Pipe::serve(data[..2000].to_vec(), flow, ".mkv");
        let (session, _gpu) = start(&pipe.path, true);
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            session.shared.state().info.is_none(),
            "not stuck in opening"
        );

        close_in_time(session);
    }

    #[test]
    fn subtitles_that_are_shown_earlier_are_there_in_time() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("media/drive/Film/Evening ferry.mkv");
        let (session, _gpu) = start(&path, true);
        // Four in the file and one beside it.
        wait_until(&session, |state| state.subtitles.list.len() == 5);
        session.choose_subtitle(Some(0));
        session.toggle_pause();

        session.shift_subtitles(-25.0);

        // Paused at the start, and the third cue is from 20 s on.
        wait_until(&session, |state| {
            let said = state.said();

            said.iter().any(|text| text.text.starts_with("English 3"))
        });
    }

    #[test]
    fn hostile_subtitles_neither_stop_playback_nor_hold_up_closing() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("media/hostile_cues.mkv");
        let (session, _gpu) = start(&path, true);
        wait_until(&session, |state| {
            state.clock.running && state.position() > 0.2
        });

        close_in_time(session);
    }

    #[test]
    fn a_few_subtitle_files_are_read_at_a_time() {
        let reads = Reads::default();
        let running = Mutex::new((0, 0));

        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    reads.run(|| {
                        let mut now = running.lock().unwrap();
                        now.0 += 1;
                        now.1 = now.1.max(now.0);
                        drop(now);
                        std::thread::sleep(Duration::from_millis(20));
                        running.lock().unwrap().0 -= 1;
                    });
                });
            }
        });

        assert_eq!(*running.lock().unwrap(), (0, READS));
    }

    #[test]
    fn closing_and_replacing_during_seeks_in_a_damaged_file() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("media/broken_holes.mkv");

        for round in 0..4 {
            let (session, _gpu) = start(&path, true);

            for seek in 0..round * 20 {
                session.seek_to(f64::from(seek % 17));
                std::thread::sleep(Duration::from_millis(3));
            }

            close_in_time(session);
        }
    }
}
