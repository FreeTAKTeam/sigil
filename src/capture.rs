use std::collections::VecDeque;

use chrono::{DateTime, Utc};

use crate::audio::SAMPLE_RATE;

pub const FRAME_MS: usize = 20;
pub const AUDIO_FRAME_LEN: usize = SAMPLE_RATE as usize * FRAME_MS / 1_000;

const ATTACK_FRAMES: usize = 2;
const PREROLL_FRAMES: usize = 3;
const HANGOVER_FRAMES: usize = 300 / FRAME_MS;
const MIN_OPEN_FRAMES: usize = 100 / FRAME_MS;
const MAX_SAMPLES: usize = 30 * SAMPLE_RATE as usize;

/// Channel peak at or above which a transmission counts as overloaded.
/// Measured on 25 November and 19 December 2026 with an RTL-SDR at 16.6 dB
/// and 29.7 dB: transmissions whose peak pinned at +1.4 to +1.7 dBFS (the
/// ceiling) carried a fixed noise floor and gave garbled transcripts ("meat
/// food", "Seep Neep Seep" for "need food"); peaks of +0.5 dBFS and below
/// were clean.
pub const OVERLOAD_DBFS: f32 = 1.0;

/// Receiver level of one 20 ms block, measured before demodulation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// Channel power in dBFS, as the squelch measures it.
    pub channel_dbfs: f32,
    /// Fraction of I/Q bytes at the ADC limits (0 or 255).
    pub adc_clipped: f32,
}

/// Receiver level over one transmission.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct SignalReport {
    /// Highest channel power of any block while the squelch was open, in dBFS.
    pub peak_dbfs: f32,
    /// Largest fraction of I/Q bytes at the ADC limits in any open block.
    pub adc_clipped_max: f32,
    /// The peak reached [`OVERLOAD_DBFS`]: the receiver was saturated and the
    /// audio is likely distorted.
    pub overloaded: bool,
}

impl SignalReport {
    fn from_level(level: Level) -> Self {
        let mut report = Self {
            peak_dbfs: f32::NEG_INFINITY,
            adc_clipped_max: 0.0,
            overloaded: false,
        };
        report.add(level);
        report
    }

    fn add(&mut self, level: Level) {
        self.peak_dbfs = self.peak_dbfs.max(level.channel_dbfs);
        self.adc_clipped_max = self.adc_clipped_max.max(level.adc_clipped);
        self.overloaded = self.peak_dbfs >= OVERLOAD_DBFS;
    }

    /// Rounds for the transcript: 0.1 dB and 0.1 % are the useful precision.
    fn rounded(self) -> Self {
        Self {
            peak_dbfs: (self.peak_dbfs * 10.0).round() / 10.0,
            adc_clipped_max: (self.adc_clipped_max * 1_000.0).round() / 1_000.0,
            ..self
        }
    }
}

fn merge(report: &mut Option<SignalReport>, level: Option<Level>) {
    if let Some(level) = level {
        match report {
            Some(report) => report.add(level),
            None => *report = Some(SignalReport::from_level(level)),
        }
    }
}

pub struct Clip {
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub first_frame: u64,
    pub signal_first_frame: u64,
    pub signal_last_frame: u64,
    pub audio: Vec<f32>,
    /// Receiver level while the squelch was open; `None` for audio that did
    /// not come from the receiver.
    pub signal: Option<SignalReport>,
}

pub enum CaptureEvent {
    Started(DateTime<Utc>),
    Completed(Clip),
}

struct Recording {
    clip: Clip,
    open_frames: usize,
    closed_frames: usize,
}

pub struct Capture {
    preroll: VecDeque<[f32; AUDIO_FRAME_LEN]>,
    onset: Option<DateTime<Utc>>,
    onset_level: Option<Level>,
    recording: Option<Recording>,
    next_frame: u64,
}

impl Capture {
    pub fn new() -> Self {
        Self::at_frame(0)
    }

    pub fn at_frame(next_frame: u64) -> Self {
        Self {
            preroll: VecDeque::with_capacity(PREROLL_FRAMES),
            onset: None,
            onset_level: None,
            recording: None,
            next_frame,
        }
    }

    #[cfg(test)]
    pub fn push(
        &mut self,
        open: bool,
        frame: &[f32; AUDIO_FRAME_LEN],
        at: DateTime<Utc>,
    ) -> Option<CaptureEvent> {
        self.push_measured(open, frame, at, None)
    }

    /// As [`Self::push`], with the block's receiver level when known.
    pub fn push_measured(
        &mut self,
        open: bool,
        frame: &[f32; AUDIO_FRAME_LEN],
        at: DateTime<Utc>,
        level: Option<Level>,
    ) -> Option<CaptureEvent> {
        let frame_index = self.next_frame;
        self.next_frame += 1;
        if let Some(recording) = &mut self.recording {
            if open {
                merge(&mut recording.clip.signal, level);
                recording.clip.audio.extend_from_slice(frame);
                recording.clip.ended_at = at;
                recording.clip.signal_last_frame = frame_index;
                recording.open_frames += 1;
                recording.closed_frames = 0;
            } else {
                // Keep short fades in the timing without feeding FM hiss to Whisper.
                recording.clip.audio.extend([0.0; AUDIO_FRAME_LEN]);
                recording.closed_frames += 1;
            }
            if recording.closed_frames >= HANGOVER_FRAMES
                || recording.clip.audio.len() >= MAX_SAMPLES
            {
                return self.finish().map(CaptureEvent::Completed);
            }
            return None;
        }

        let previous_onset = self.onset.take();
        let onset_level = self.onset_level.take();
        if open {
            if let Some(start) = previous_onset {
                let mut signal = None;
                merge(&mut signal, onset_level);
                merge(&mut signal, level);
                let mut audio = Vec::with_capacity(SAMPLE_RATE as usize * 2);
                let first_frame = frame_index - self.preroll.len() as u64;
                for previous in self.preroll.drain(..) {
                    audio.extend(previous);
                }
                audio.extend_from_slice(frame);
                self.recording = Some(Recording {
                    clip: Clip {
                        started_at: start,
                        ended_at: at,
                        first_frame,
                        signal_first_frame: frame_index - 1,
                        signal_last_frame: frame_index,
                        audio,
                        signal,
                    },
                    open_frames: ATTACK_FRAMES,
                    closed_frames: 0,
                });
                return Some(CaptureEvent::Started(start));
            }
            self.onset = Some(at);
            self.onset_level = level;
        }
        if self.preroll.len() == PREROLL_FRAMES {
            self.preroll.pop_front();
        }
        self.preroll.push_back(*frame);
        None
    }

    pub fn finish(&mut self) -> Option<Clip> {
        let mut recording = self.recording.take()?;
        // Preserve one short silent block after the last carrier to retain its edge.
        let trim_frames = recording.closed_frames.saturating_sub(1);
        let audio = &mut recording.clip.audio;
        audio.truncate(audio.len() - trim_frames * AUDIO_FRAME_LEN);
        recording.clip.signal = recording.clip.signal.map(SignalReport::rounded);
        (recording.open_frames >= MIN_OPEN_FRAMES).then_some(recording.clip)
    }

    pub fn active(&self) -> bool {
        self.recording.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_transmissions_close_and_rearm_with_short_fades() {
        let mut capture = Capture::new();
        let audio = [0.5; AUDIO_FRAME_LEN];
        let noise = [0.9; AUDIO_FRAME_LEN];
        let time = Utc::now();
        for _ in 0..2 {
            assert!(capture.push(false, &noise, time).is_none());
            assert!(capture.push(true, &audio, time).is_none());
            assert!(matches!(
                capture.push(true, &audio, time),
                Some(CaptureEvent::Started(at)) if at == time
            ));
            // An RF fade shorter than the hangover must stay in the same clip.
            assert!(capture.push(false, &noise, time).is_none());
            for _ in 0..3 {
                assert!(capture.push(true, &audio, time).is_none());
            }
            for _ in 1..HANGOVER_FRAMES {
                assert!(capture.push(false, &noise, time).is_none());
            }
            let Some(CaptureEvent::Completed(clip)) = capture.push(false, &noise, time) else {
                panic!("squelch close did not complete the transmission");
            };
            assert_eq!(clip.audio.len(), 8 * AUDIO_FRAME_LEN);
            assert_eq!(
                &clip.audio[3 * AUDIO_FRAME_LEN..4 * AUDIO_FRAME_LEN],
                &[0.0; AUDIO_FRAME_LEN]
            );
            assert!(capture.finish().is_none());
        }
    }

    #[test]
    fn the_signal_report_covers_only_the_transmission() {
        let mut capture = Capture::new();
        let audio = [0.5; AUDIO_FRAME_LEN];
        let time = Utc::now();
        let level = |channel_dbfs, adc_clipped| {
            Some(Level {
                channel_dbfs,
                adc_clipped,
            })
        };
        // A strong idle block before the carrier must not count.
        capture.push_measured(false, &audio, time, level(5.0, 0.9));
        capture.push_measured(true, &audio, time, level(-12.04, 0.0));
        capture.push_measured(true, &audio, time, level(-3.0, 0.0));
        for peak in [1.56, -8.0, -9.0] {
            capture.push_measured(true, &audio, time, level(peak, 0.1234));
        }
        // Closed blocks during the hangover must not count either.
        for _ in 0..HANGOVER_FRAMES - 1 {
            capture.push_measured(false, &audio, time, level(5.0, 0.9));
        }
        let Some(CaptureEvent::Completed(clip)) =
            capture.push_measured(false, &audio, time, level(5.0, 0.9))
        else {
            panic!("the transmission did not complete");
        };
        assert_eq!(
            clip.signal,
            Some(SignalReport {
                peak_dbfs: 1.6,
                adc_clipped_max: 0.123,
                overloaded: true,
            })
        );

        // Below the threshold, and without measurements, nothing is flagged.
        for (peak, expected) in [(0.5, Some(false)), (f32::NAN, None)] {
            let mut capture = Capture::new();
            let measured = (!peak.is_nan()).then_some(Level {
                channel_dbfs: peak,
                adc_clipped: 0.0,
            });
            for _ in 0..MIN_OPEN_FRAMES + 2 {
                capture.push_measured(true, &audio, time, measured);
            }
            let clip = capture.finish().expect("a complete transmission");
            assert_eq!(clip.signal.map(|signal| signal.overloaded), expected);
        }
    }

    #[test]
    fn brief_carrier_spike_is_not_submitted() {
        let mut capture = Capture::new();
        let frame = [0.0; AUDIO_FRAME_LEN];
        let time = Utc::now();
        assert!(capture.push(true, &frame, time).is_none());
        for _ in 0..HANGOVER_FRAMES {
            assert!(capture.push(false, &frame, time).is_none());
        }
        assert!(capture.finish().is_none());
    }
}
