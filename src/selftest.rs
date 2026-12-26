//! `feather-player --self-test`: plays a file, seeks, and writes how far apart sound and picture were. It
//! passes only when the run proves that: with both streams, a sound card, all of the asked playing
//! time, and pictures that the display itself reported.

use crate::player::{Session, Shown};
use crate::sys::{self, SECOND};

/// The most that sound and picture may be apart, in milliseconds.
const LIMIT: f64 = 40.0;
/// How long playback may stand still, also before it starts, until the test gives up.
const STALL_LIMIT: f64 = 20.0;
/// How long to wait for what was measured or shown last: the display reports late.
const REPORT_LIMIT: f64 = 1.5;
/// The part of the pictures that were due which the display must have confirmed.
const COVERAGE: f64 = 0.9;
/// Seconds that the sound of a file may end before what plays with it.
const SOUND_LOST: f64 = 0.5;
/// Times of pictures are rounded, often to milliseconds.
const TIME_TOLERANCE: f64 = 0.002;

/// What a run measured, as far as the verdict needs it.
#[derive(Clone, Copy)]
struct Results {
    video: bool,
    /// The file has sound, and it lasted as long as it was needed.
    audio: bool,
    /// Sound or picture stopped for good while the file played.
    stream_failed: bool,
    sound_card: bool,
    requested: f64,
    playing: f64,
    seeks: u32,
    /// Seeks whose first picture covered the target and was confirmed by the display.
    confirmed_seeks: u32,
    expected_pictures: f64,
    measured_pictures: usize,
    worst: f64,
}

/// Why the run does not prove that sound and picture stay together. Empty when it does.
fn faults(results: &Results) -> Vec<&'static str> {
    let enough = results.measured_pictures as f64 >= results.expected_pictures * COVERAGE;
    let checks = [
        (!results.video, "no-picture"),
        (!results.audio, "no-sound"),
        (results.stream_failed, "stream-failed"),
        (!results.sound_card, "no-sound-card"),
        (results.playing < results.requested - 0.1, "ended-early"),
        (
            results.confirmed_seeks < results.seeks,
            "seek-not-confirmed",
        ),
        (
            results.measured_pictures == 0 || !enough,
            "too-few-measured",
        ),
        (results.worst > LIMIT, "apart"),
    ];

    checks
        .into_iter()
        .filter_map(|(failed, reason)| failed.then_some(reason))
        .collect()
}

/// Picture minus sound in milliseconds. The first picture after a seek is shown before the sound
/// moves, and may have started before the target. So it only counts as late: by how much the sound
/// had passed the target, or the picture's own later start, when it reached the screen.
fn difference(picture: f64, sound: f64, first: Option<f64>) -> f64 {
    let difference = match first {
        Some(target) => (picture.max(target) - sound).min(0.0),
        None => picture - sound,
    };

    difference * 1000.0
}

/// Whether a picture is the one to see at `target`.
fn covers(picture: f64, duration: f64, target: f64) -> bool {
    picture <= target + TIME_TOLERANCE && picture + duration >= target - TIME_TOLERANCE
}

pub struct SelfTest {
    seconds: f64,
    seeks: u32,
    opened: i64,
    /// When the clock first ran.
    started: Option<i64>,
    last_step: i64,
    /// How long the clock has run.
    playing: f64,
    /// When `playing` last grew.
    moved: i64,
    seeks_done: u32,
    /// The target of the latest seek, until its first picture is confirmed.
    unconfirmed: Option<f64>,
    confirmed_seeks: u32,
    seeking_since: Option<i64>,
    slowest_seek: f64,
    differences: Vec<f64>,
    first_worst: f64,
    measured: usize,
    message: Option<String>,
    /// When everything that was asked for had played, or nothing more could.
    over_since: Option<i64>,
    finished: bool,
}

impl SelfTest {
    pub fn new(seconds: f64, seeks: u32) -> SelfTest {
        let now = sys::now();

        SelfTest {
            seconds,
            seeks,
            opened: now,
            started: None,
            last_step: now,
            playing: 0.0,
            moved: now,
            seeks_done: 0,
            unconfirmed: None,
            confirmed_seeks: 0,
            seeking_since: None,
            slowest_seek: 0.0,
            differences: Vec::new(),
            first_worst: 0.0,
            measured: 0,
            message: None,
            over_since: None,
            finished: false,
        }
    }

    fn write_sync(&mut self, shown: Vec<Shown>) {
        let start = self.started.unwrap_or(self.opened);

        for picture in shown {
            // Both are times in the file. At another speed, the viewer sees the gap pass faster.
            let difference =
                difference(picture.picture, picture.sound, picture.first) / picture.speed;
            self.differences.push(difference.abs());
            self.measured += usize::from(picture.from_display);
            let mut first = String::new();

            if let Some(target) = picture.first {
                self.first_worst = self.first_worst.max(difference.abs());
                first = format!(" first target={target:.3}");

                if self.unconfirmed == Some(target)
                    && picture.on_screen
                    && covers(picture.picture, picture.duration, target)
                {
                    self.unconfirmed = None;
                    self.confirmed_seeks += 1;
                }
            }

            println!(
                "sync t={:.3} picture={:.3} sound={:.3} diff_ms={difference:.1} source={}{first}",
                (picture.at - start) as f64 / SECOND,
                picture.picture,
                picture.sound,
                match (picture.from_display, picture.first, picture.on_screen) {
                    (true, ..) => "display",
                    // No later than this: a later present was on the screen then.
                    (false, Some(_), true) => "bound",
                    _ => "estimate",
                },
            );
        }
    }

    /// Returns the exit code when the test is over.
    pub fn step(&mut self, session: &Session) -> Option<i32> {
        let now = sys::now();
        let elapsed = (now - self.last_step) as f64 / SECOND;
        self.last_step = now;

        let mut state = session.shared.state();
        let shown = state.shown.as_mut().map(std::mem::take).unwrap_or_default();
        let running = state.clock.running;
        let speed = state.speed;
        let (info, ended, failed, hardware, silent) = (
            state.info,
            state.ended,
            state.failed,
            state.hardware,
            state.silent,
        );
        // Only a message that reached the screen is one that the user was given.
        let (message, presented) = (state.message.clone(), state.presented.clone());
        drop(state);

        if presented != self.message {
            self.message = presented;

            if let Some(text) = &self.message {
                println!("message text={text}");
            }
        }

        if running {
            if self.started.is_none() {
                self.started = Some(now);

                if let Some(info) = info {
                    println!(
                        "open video={} audio={} decoder={} output={}",
                        info.has_video,
                        info.has_audio,
                        if hardware {
                            "graphics-card"
                        } else {
                            "processor"
                        },
                        if silent { "silent" } else { "sound-card" },
                    );
                }
            } else {
                if (self.playing + elapsed) as u64 > self.playing as u64 {
                    println!("playing s={:.1}", self.playing + elapsed);
                }

                self.playing += elapsed;
                self.moved = now;
            }

            if let Some(since) = self.seeking_since.take() {
                let took = (now - since) as f64 / SECOND * 1000.0;
                self.slowest_seek = self.slowest_seek.max(took);
                println!("resumed n={} after_ms={took:.0}", self.seeks_done);
            }
        }

        self.write_sync(shown);

        let stalled = (now - self.moved) as f64 / SECOND > STALL_LIMIT;
        let spacing = self.seconds / f64::from(self.seeks + 1);

        if !ended
            && self.seeks_done < self.seeks
            && self.seeking_since.is_none()
            && self.playing >= spacing * f64::from(self.seeks_done + 1)
        {
            self.seeks_done += 1;
            // Steps of the golden ratio spread the targets over the file, forwards and back.
            let part = (f64::from(self.seeks_done) * 0.618_034).fract();
            let duration = info.and_then(|info| info.duration).unwrap_or(0.0);
            let target = part * (duration - spacing * speed - 2.0).max(0.0);
            println!("seek n={} to={target:.3}", self.seeks_done);
            self.seeking_since = Some(now);
            self.unconfirmed = Some(target);
            session.seek_to(target);

            return None;
        }

        if failed || ended || stalled || self.playing >= self.seconds {
            self.over_since.get_or_insert(now);
        } else {
            self.over_since = None;
        }

        let waited = (now - self.over_since?) as f64 / SECOND;
        let complete = self.unconfirmed.is_none() && message == self.message;

        // The last reports of the display, and the last message, come a little later.
        if waited < REPORT_LIMIT && !(failed && complete) {
            return None;
        }

        if message.is_some() && message != self.message {
            println!("message not shown");
        }

        let code = self.finish(session);

        Some(if failed { 2 } else { code })
    }

    /// The window goes before the test is over.
    pub fn closed(&mut self) {
        if !self.finished {
            self.finished = true;
            println!("summary result=fail reasons=closed");
        }
    }

    fn finish(&mut self, session: &Session) -> i32 {
        self.finished = true;
        let state = session.shared.state();
        let (info, dropped, underruns, silent) =
            (state.info, state.dropped, state.underruns, state.silent);
        let (speed, unheard, stream_failed) = (state.speed, state.unheard, state.stream_failed);
        drop(state);

        self.differences.sort_by(f64::total_cmp);
        let count = self.differences.len();
        let at = |part: f64| {
            self.differences
                .get(((count as f64 * part) as usize).min(count.saturating_sub(1)))
                .copied()
                .unwrap_or(0.0)
        };
        let (median, high, worst) = (at(0.5), at(0.99), at(1.0));
        let results = Results {
            video: info.is_some_and(|info| info.has_video),
            // Sync against silence that the player made up proves nothing.
            audio: info.is_some_and(|info| info.has_audio) && unheard < SOUND_LOST,
            stream_failed,
            sound_card: !silent,
            requested: self.seconds,
            playing: self.playing,
            seeks: self.seeks,
            confirmed_seeks: self.confirmed_seeks,
            expected_pictures: info.map_or(0.0, |info| self.playing * speed / info.frame_duration),
            measured_pictures: self.measured,
            worst,
        };
        let faults = faults(&results);

        println!(
            "summary playing_s={:.1} pictures={count} measured={} expected={:.0} dropped={dropped} \
             underruns={underruns} seeks={}/{} slowest_seek_ms={:.0} median_ms={median:.1} \
             p99_ms={high:.1} max_ms={worst:.1} first_max_ms={:.1} limit_ms={LIMIT} result={} \
             reasons={}",
            self.playing,
            self.measured,
            results.expected_pictures,
            self.confirmed_seeks,
            self.seeks,
            self.slowest_seek,
            self.first_worst,
            if faults.is_empty() { "pass" } else { "fail" },
            faults.join(","),
        );

        i32::from(!faults.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Results {
        Results {
            video: true,
            audio: true,
            stream_failed: false,
            sound_card: true,
            requested: 60.0,
            playing: 60.0,
            seeks: 20,
            confirmed_seeks: 20,
            expected_pictures: 1800.0,
            measured_pictures: 1750,
            worst: 12.0,
        }
    }

    #[test]
    fn a_complete_run_passes() {
        assert!(faults(&good()).is_empty());
    }

    #[test]
    fn a_run_that_proves_too_little_fails() {
        type Change = fn(&mut Results);
        let cases: [(Change, &str); 9] = [
            (|r| r.video = false, "no-picture"),
            (|r| r.audio = false, "no-sound"),
            (|r| r.stream_failed = true, "stream-failed"),
            (|r| r.sound_card = false, "no-sound-card"),
            // A stalled or cut run.
            (|r| r.playing = 48.0, "ended-early"),
            (|r| r.confirmed_seeks = 19, "seek-not-confirmed"),
            (|r| r.measured_pictures = 1500, "too-few-measured"),
            (
                |r| (r.measured_pictures, r.expected_pictures) = (0, 0.0),
                "too-few-measured",
            ),
            (|r| r.worst = 40.1, "apart"),
        ];

        for (change, reason) in cases {
            let mut results = good();
            change(&mut results);
            assert_eq!(faults(&results), [reason]);
        }
    }

    #[test]
    fn the_first_picture_after_a_seek_counts_when_it_is_late() {
        // It started before the target and is on screen before the sound moves.
        assert_eq!(difference(9.97, 10.0, Some(10.0)), 0.0);
        assert!((difference(9.97, 10.05, Some(10.0)) + 50.0).abs() < 1e-6);
        // A file whose picture starts later shows it early, as a still.
        assert_eq!(difference(2.0, 0.0, Some(0.0)), 0.0);
        // Any other picture is measured both ways.
        assert!((difference(9.97, 10.0, None) + 30.0).abs() < 1e-6);
    }

    #[test]
    fn only_the_picture_of_the_target_confirms_a_seek() {
        assert!(covers(9.97, 0.0333, 10.0));
        assert!(!covers(9.9, 0.0333, 10.0));
        assert!(!covers(10.03, 0.0333, 10.0));
    }
}
