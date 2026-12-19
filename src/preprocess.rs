//! Offline voice conditioning. Never alter the saved clip, BSS samples or timing.
use anyhow::Result;
use kodiak_core::{AudioInput, Category, Engine, Intent, KodiakResult, RejectReason};
use kodiak_intent::DeterministicClassifier;
use rustfft::{FftPlanner, num_complex::Complex};
use std::{io::Write, path::PathBuf, sync::LazyLock};

const SIZE: usize = 512;
const HOP: usize = SIZE / 4;
const BINS: usize = SIZE / 2 + 1;

fn trim(samples: &[f32]) -> &[f32] {
    // Only trim the exact zero suffix left by BSS masking. Preserve quiet speech.
    let end = samples.iter().rposition(|&v| v != 0.0).map_or(0, |i| i + 1);
    // The receiver opens with a short loud burst followed by a quiet gap.
    // Never unconditionally cut the first syllable of a voice note.
    let energy = |x: &[f32]| x.iter().map(|s| s * s).sum::<f32>();
    let start =
        if end > 3200 && energy(&samples[..960]) > 2.4 && energy(&samples[1280..1600]) < 0.032 {
            1600
        } else {
            0
        };
    &samples[start..end]
}

fn clean(samples: &[f32]) -> Vec<f32> {
    let x = trim(samples);
    if x.len() < SIZE * 2 {
        return samples.to_vec();
    }
    // 32 ms periodic Hann, 8 ms hop. Center each frame with zero padding.
    let window: Vec<_> = (0..SIZE)
        .map(|i| {
            let phase = std::f64::consts::TAU * f64::from(u16::try_from(i).unwrap()) / 512.0;
            0.5 - 0.5 * phase.cos()
        })
        .collect();
    let mut planner = FftPlanner::<f64>::new();
    let forward = planner.plan_fft_forward(SIZE);
    let inverse = planner.plan_fft_inverse(SIZE);
    let mut padded = vec![0.0; x.len().div_ceil(HOP) * HOP + SIZE];
    for (dest, &sample) in padded[SIZE / 2..].iter_mut().zip(x) {
        *dest = f64::from(sample);
    }
    let mut spectra = Vec::new();
    for frame in padded.windows(SIZE).step_by(HOP) {
        let mut bins: Vec<_> = frame
            .iter()
            .zip(&window)
            .map(|(x, w)| Complex::new(x * w, 0.0))
            .collect();
        forward.process(&mut bins);
        spectra.push(bins);
    }
    // Estimate station noise independently for each frequency using its
    // lower quartile across frames. Retain a floor to avoid hard spectral holes.
    let mut levels = vec![0.0; spectra.len()];
    let q = (levels.len() - 1) / 4;
    let fraction = [0.0, 0.25, 0.5, 0.75][(levels.len() - 1) % 4];
    for bin in 0..BINS {
        for (level, frame) in levels.iter_mut().zip(&spectra) {
            *level = frame[bin].norm();
        }
        levels.select_nth_unstable_by(q, f64::total_cmp);
        let mut noise = levels[q];
        if fraction > 0.0 {
            let next = levels[q + 1..]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            noise += fraction * (next - noise);
        }
        for frame in &mut spectra {
            let gain = (1.0 - (3.0 * noise / (frame[bin].norm() + 2.56e-7)).powi(2)).max(0.08);
            frame[bin] *= gain;
            if bin > 0 && bin < SIZE / 2 {
                frame[SIZE - bin] = frame[bin].conj();
            }
        }
    }
    let mut output = vec![0.0; padded.len()];
    let mut weights = vec![0.0; padded.len()];
    for (index, frame) in spectra.iter_mut().enumerate() {
        inverse.process(frame);
        for (i, &w) in window.iter().enumerate() {
            let k = index * HOP + i;
            output[k] += frame[i].re * w;
            weights[k] += 512.0 * w * w;
        }
    }
    let mut peak = 0.0_f64;
    let range = SIZE / 2..SIZE / 2 + x.len();
    for i in range.clone() {
        output[i] /= weights[i];
        peak = peak.max(output[i].abs());
    }
    let scale = (0.75 / peak).min(32.0);
    #[allow(clippy::cast_possible_truncation)]
    output[range].iter().map(|v| (v * scale) as f32).collect()
}

static CLASSIFIER: LazyLock<DeterministicClassifier> = LazyLock::new(DeterministicClassifier::new);

fn eligible(original: &KodiakResult) -> bool {
    matches!(original, KodiakResult::Rejected { rejection, transcript, .. }
        if rejection.category == Some(Category::Mecp)
        && matches!(rejection.reason, RejectReason::MissingParameter | RejectReason::InvalidParameter)
        && CLASSIFIER.explicit_severity(transcript).is_some())
}

fn use_retry(original: &KodiakResult, candidate: &KodiakResult) -> bool {
    eligible(original)
        && matches!(candidate, KodiakResult::Intent {
        intent: Intent::MecpReport(report), transcript, ..
    } if report.codes.len()==1 && report.parameters.is_empty()
       && CLASSIFIER.explicit_severity(original.transcript()) == Some(report.severity)
       && CLASSIFIER.explicit_severity(transcript) == Some(report.severity))
}

/// Keep a 50 ms release. Never cut nonzero samples or change internal pauses.
fn short_tail(x: &[f32]) -> Option<&[f32]> {
    let end = x.iter().rposition(|&v| v != 0.0)? + 1;
    (x.len() - end > 800).then(|| &x[..end + 800])
}

#[derive(serde::Serialize, Default)]
pub struct Attempts {
    pub shortened: Option<KodiakResult>,
    pub cleaned: Option<KodiakResult>,
    pub selected: Option<&'static str>,
}

impl Attempts {
    pub fn result(&self) -> Option<&KodiakResult> {
        match self.selected {
            Some("shortened") => self.shortened.as_ref(),
            Some("cleaned") => self.cleaned.as_ref(),
            _ => None,
        }
    }
}

/// Parakeet sometimes returns no words for a clear, full-level transmission:
/// 13 of 124 lines of a scripted reading on 19 December 2026. The same audio
/// with a shortened tail or cleaned often reads.
fn silent(original: &KodiakResult) -> bool {
    original.transcript().trim().is_empty()
}

/// With no first reading to check against, accept only a plain one-code MECP
/// report whose severity is spoken, and only when the other attempt reads
/// neither a different command nor a cancellation.
fn use_silent_retry(candidate: &KodiakResult, other: Option<&KodiakResult>) -> bool {
    let plain = matches!(candidate, KodiakResult::Intent {
        intent: Intent::MecpReport(report), transcript, ..
    } if report.codes.len() == 1 && report.parameters.is_empty()
       && CLASSIFIER.explicit_severity(transcript) == Some(report.severity));
    plain
        && other.is_none_or(|other| {
            !veto(other)
                && match (other, candidate) {
                    (
                        KodiakResult::Intent { intent: a, .. },
                        KodiakResult::Intent { intent: b, .. },
                    ) => a == b,
                    _ => true,
                }
        })
}

fn veto(result: &KodiakResult) -> bool {
    matches!(result, KodiakResult::Rejected {rejection,..} if matches!(rejection.reason,
        RejectReason::Cancelled | RejectReason::Contradictory | RejectReason::Ambiguous))
}

/// Offline comparisons also evaluate cleaning on clips the live path skips.
pub fn retry(
    engine: &Engine,
    x: &[f32],
    original: &KodiakResult,
    compare_all: bool,
) -> Result<Attempts> {
    if silent(original) {
        let shortened = short_tail(x)
            .map(|s| engine.process_audio(&AudioInput::mono_16k(s.to_vec())))
            .transpose()?;
        let cleaned = Some(engine.process_audio(&AudioInput::mono_16k(clean(x)))?);
        let selected = if shortened
            .as_ref()
            .is_some_and(|r| use_silent_retry(r, cleaned.as_ref()))
        {
            Some("shortened")
        } else if cleaned
            .as_ref()
            .is_some_and(|r| use_silent_retry(r, shortened.as_ref()))
        {
            Some("cleaned")
        } else {
            None
        };
        return Ok(Attempts {
            shortened,
            cleaned,
            selected,
        });
    }
    if !compare_all && !eligible(original) {
        return Ok(Attempts::default());
    }
    let shortened = short_tail(x)
        .map(|s| engine.process_audio(&AudioInput::mono_16k(s.to_vec())))
        .transpose()?;
    let tail_ok = shortened.as_ref().is_some_and(|r| use_retry(original, r));
    let blocked = shortened
        .as_ref()
        .is_some_and(|r| veto(r) || matches!(r, KodiakResult::Intent { .. }));
    let cleaned = if compare_all || !blocked {
        Some(engine.process_audio(&AudioInput::mono_16k(clean(x)))?)
    } else {
        None
    };
    let selected = if tail_ok {
        Some("shortened")
    } else if !blocked && cleaned.as_ref().is_some_and(|r| use_retry(original, r)) {
        Some("cleaned")
    } else {
        None
    };
    Ok(Attempts {
        shortened,
        cleaned,
        selected,
    })
}

pub fn compare(engine: &Engine, paths: &[PathBuf]) -> Result<()> {
    let mut out = std::io::stdout().lock();
    for path in paths {
        let samples = crate::audio::read_wav(path)?;
        let before = engine.process_audio(&AudioInput::mono_16k(samples.clone()))?;
        let attempts = retry(engine, &samples, &before, true)?;
        writeln!(
            out,
            "{}",
            serde_json::json!({"file":path,"before":before,"attempts":attempts})
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kodiak_core::TextInput;

    #[test]
    fn release_keeps_all_speech_and_internal_silence() {
        let mut audio = vec![0.0; 4000];
        assert!(short_tail(&audio).is_none());
        audio[0] = 0.1;
        audio[1900] = 0.0001;
        assert_eq!(short_tail(&audio), Some(&audio[..2701]));
        assert!(short_tail(&audio[..2701]).is_none());
    }

    #[test]
    fn short_or_silent_buffers_are_safe() {
        for n in [0, 1, SIZE, 16_000] {
            let x = vec![0.0; n];
            assert_eq!(clean(&x), x);
        }
        assert_eq!(clean(&[0.01; 639]), vec![0.01; 639]);
    }

    #[test]
    fn trims_masked_tail_and_only_a_separated_opening_burst() {
        let mut x = vec![0.1; 6400];
        x[4800..].fill(0.0);
        assert_eq!(trim(&x), &x[..4800]);
        x[1280..1600].fill(0.001);
        assert_eq!(trim(&x), &x[1600..4800]);
        x[0..960].fill(0.001);
        assert_eq!(trim(&x), &x[..4800]);
    }

    #[test]
    fn clean_preserves_partial_frame_and_bounds_peak() {
        let mut x = vec![0.002; 4203];
        x[1977] = -0.5;
        let y = clean(&x);
        assert_eq!(y.len(), x.len());
        assert!(y.iter().all(|v| v.is_finite() && v.abs() <= 0.751));
        assert!((y[1977] + 0.75).abs() < 0.001);
        assert_eq!(y, clean(&x));
    }

    #[test]
    fn retry_requires_a_rejected_report_and_matching_explicit_severity() {
        let engine = Engine::new(DeterministicClassifier::new());
        let parse = |t: &str| engine.process_text(&TextInput::new(t));
        let original = parse("Kodiak normal meat feet");
        let fixed = parse("Kodiak normal need food");
        assert!(use_retry(&original, &fixed));
        for text in [
            "Kodiak mayday need food",
            "Kodiak normal food and water",
            "Kodiak list users",
            "Kodiak normal need food four people",
            "normal food",
        ] {
            assert!(!use_retry(&original, &parse(text)), "{text}");
        }
        for text in [
            "",
            "normal food",
            "Kodiak normal food",
            "Kodiak normal cancel meat feet",
            "Kodiak normal mayday meat feet",
            "Kodiak meat feet",
            "Kodiak normal not meat feet",
        ] {
            assert!(!use_retry(&parse(text), &fixed), "{text}");
        }
    }

    #[test]
    fn an_empty_reading_takes_a_plain_report_no_other_attempt_contradicts() {
        let engine = Engine::new(DeterministicClassifier::new());
        let parse = |t: &str| engine.process_text(&TextInput::new(t));
        assert!(silent(&parse("")) && silent(&parse("  ")));
        assert!(!silent(&parse("Narcotic, urgent, severe bleeding.")));
        let bleeding = parse("cardiac, urgent, severe bleeding.");
        for other in [
            None,
            Some(parse("Cardiac, urgent, severe bleeding.")),
            Some(parse("Narcotic, urgent, severe bleeding.")),
            Some(parse("Kodiak, urgen, severe bleeding")),
            Some(parse("")),
        ] {
            assert!(use_silent_retry(&bleeding, other.as_ref()), "{other:?}");
        }
        for other in [
            parse("Kodiak urgent need food"),
            parse("Kodiak mayday severe bleeding"),
            parse("Kodiak urgent cancel severe bleeding"),
        ] {
            assert!(!use_silent_retry(&bleeding, Some(&other)), "{other:?}");
        }
        for candidate in [
            "Kodiak severe bleeding",
            "Kodiak urgent severe bleeding four people",
            "Kodiak urgent severe bleeding, need water",
            "Kodiak hostile, three hundred meters, six o'clock",
            "Kodiak list users",
            "urgent severe bleeding",
        ] {
            assert!(!use_silent_retry(&parse(candidate), None), "{candidate}");
        }
    }
}
