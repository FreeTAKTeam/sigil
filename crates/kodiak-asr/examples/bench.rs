//! Load one recognizer, then time the full Kodiak sequence on 16 kHz mono WAVs.
//!
//! ```text
//! bench [options] <whisper|parakeet> <model> [file.wav ...]
//!
//! cargo run --release -p kodiak-asr --example bench -- whisper models/ggml-base.en.bin a.wav b.wav
//! cargo run --release -p kodiak-asr --features parakeet --example bench -- parakeet models/<dir> a.wav
//! cargo run --release -p kodiak-asr --features parakeet --example bench -- \
//!     --decoding beam:4 --hotwords kodiak-en --manifest clips.jsonl parakeet models/<dir>
//! ```
//!
//! Options (Parakeet only, except `--manifest` and `--json`):
//!
//! - `--decoding greedy|beam:<paths>`: search method (default greedy).
//! - `--hotwords <file|kodiak-en>`: phrases to favour; `kodiak-en` is the
//!   bundled list. Needs `beam`.
//! - `--hotwords-score <f>`: default boost per word piece (default 1.5).
//! - `--manifest <file.jsonl>`: score labelled clips. Each line is
//!   `{"wav": "clip.wav", "text": "what was said"}` with an optional `note`;
//!   `wav` is relative to the manifest. The expected Kodiak result is the
//!   result of the reference text, so only the words need labelling.
//! - `--json <file>`: write every clip's result and outcome.
//!
//! With a manifest, each clip gets one outcome:
//!
//! | Outcome | Expected | Recognized | Sent to RCH |
//! |---|---|---|---|
//! | `correct` | anything | the same chat, intent or rejection | as intended |
//! | `text_differs` | an intent | the same intent but for its free text | the command, with other details |
//! | `wrong` | an intent or a rejection | a different intent | a wrong command |
//! | `false_activation` | chat | an intent | a command nobody gave |
//! | `rejected` | chat or an intent | a rejection | nothing |
//! | `missed` | an intent or a rejection | chat | the command as chat text |
//!
//! Intents match when their type, category, name and data are equal; chat
//! and rejections match on type alone. `text_differs` covers MECP reports
//! that differ only in the free descriptive text (`parameters.text` and its
//! copy at the end of `content`), such as "Northgate" against "north gate". WER compares lower-case words without
//! punctuation, so "200" against "two hundred" counts as errors.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use kodiak_core::{AudioInput, Engine, KodiakResult, TextInput, Transcriber};
use kodiak_intent::DeterministicClassifier;
use serde_json::{Value, json};

type Error = Box<dyn std::error::Error>;

#[derive(Default)]
struct Options {
    decoding: Option<String>,
    hotwords: Option<String>,
    hotwords_score: Option<f32>,
    manifest: Option<PathBuf>,
    json: Option<PathBuf>,
    positional: Vec<String>,
}

fn parse_options() -> Result<Options, Error> {
    let mut options = Options::default();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .ok_or_else(|| format!("{argument} needs a value"))
        };
        match argument.as_str() {
            "--decoding" => options.decoding = Some(value()?),
            "--hotwords" => options.hotwords = Some(value()?),
            "--hotwords-score" => options.hotwords_score = Some(value()?.parse()?),
            "--manifest" => options.manifest = Some(value()?.into()),
            "--json" => options.json = Some(value()?.into()),
            _ => options.positional.push(argument),
        }
    }
    Ok(options)
}

fn main() -> Result<(), Error> {
    let options = parse_options()?;
    let [backend, model, wavs @ ..] = options.positional.as_slice() else {
        return Err("usage: bench [options] <whisper|parakeet> <model> [file.wav ...]".into());
    };
    let started = Instant::now();
    let (transcriber, setup) = load(backend, Path::new(model), &options)?;
    let engine = Engine::new(DeterministicClassifier::new()).with_transcriber(transcriber);
    println!("{setup}; model load: {} ms", started.elapsed().as_millis());
    for wav in wavs {
        let Some(samples) = read_wav(Path::new(wav))? else {
            println!("{wav}: skipped, not 16 kHz mono PCM");
            continue;
        };
        let seconds = duration(&samples);
        let started = Instant::now();
        let result = engine.process_audio(&AudioInput::mono_16k(samples))?;
        let elapsed = started.elapsed().as_secs_f64();
        println!(
            "{wav}: audio {seconds:.2} s, processed in {:.0} ms (real-time factor {:.2}) -> {}",
            elapsed * 1000.0,
            elapsed / seconds,
            serde_json::to_string(&result)?
        );
    }
    if let Some(manifest) = &options.manifest {
        score_manifest(&engine, manifest, &setup, options.json.as_deref())?;
    }
    Ok(())
}

fn load(
    backend: &str,
    model: &Path,
    options: &Options,
) -> Result<(Box<dyn Transcriber>, String), Error> {
    match backend {
        #[cfg(feature = "whisper")]
        "whisper" => {
            if options.decoding.is_some() || options.hotwords.is_some() {
                return Err("--decoding and --hotwords apply to parakeet only".into());
            }
            Ok((
                kodiak_asr::load(kodiak_asr::Backend::Whisper, model)?,
                "whisper".into(),
            ))
        }
        #[cfg(feature = "parakeet")]
        "parakeet" => load_parakeet(model, options),
        other => Err(format!("backend {other} is not enabled").into()),
    }
}

#[cfg(feature = "parakeet")]
fn load_parakeet(model: &Path, options: &Options) -> Result<(Box<dyn Transcriber>, String), Error> {
    use kodiak_asr::{Decoding, KODIAK_HOTWORDS_EN, ParakeetOptions, PieceTable, parse_hotwords};
    let mut parakeet = ParakeetOptions::default();
    let mut setup = String::from("parakeet greedy");
    if let Some(decoding) = &options.decoding {
        parakeet.decoding = match decoding.split_once(':') {
            None if decoding == "greedy" => Decoding::Greedy,
            None if decoding == "beam" => Decoding::Beam { paths: 4 },
            Some(("beam", paths)) => Decoding::Beam {
                paths: paths.parse()?,
            },
            _ => return Err(format!("unknown --decoding {decoding}").into()),
        };
        setup = format!("parakeet {decoding}");
    }
    if let Some(score) = options.hotwords_score {
        parakeet.hotwords_score = score;
    }
    if let Some(source) = &options.hotwords {
        let text = if source == "kodiak-en" {
            KODIAK_HOTWORDS_EN.to_owned()
        } else {
            std::fs::read_to_string(source)?
        };
        parakeet.hotwords = parse_hotwords(&text)?;
        let tokens = std::fs::read_to_string(model.join("tokens.txt"))?;
        let (_, skipped) =
            PieceTable::from_tokens(&tokens).encode(&parakeet.hotwords, parakeet.hotwords_score);
        if !skipped.is_empty() {
            println!(
                "hotwords without word pieces, skipped: {}",
                skipped.join(", ")
            );
        }
        setup = format!(
            "{setup}, {} hotwords from {source} (score {})",
            parakeet.hotwords.len(),
            parakeet.hotwords_score
        );
    }
    Ok((kodiak_asr::load_parakeet(model, &parakeet)?, setup))
}

fn read_wav(path: &Path) -> Result<Option<Vec<f32>>, Error> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    if spec.channels != 1
        || spec.sample_rate != 16_000
        || spec.sample_format != hound::SampleFormat::Int
    {
        return Ok(None);
    }
    // Scale as Sigil's `read_wav_native` does, by 2^(1 - bits): 16-bit
    // samples divide by 32768, not 32767. The difference is enough to flip
    // Parakeet on a borderline word.
    let scale = 2_f64.powi(1 - i32::from(spec.bits_per_sample));
    #[expect(clippy::cast_possible_truncation)]
    let samples = reader
        .samples::<i32>()
        .map(|s| s.map(|s| (f64::from(s) * scale) as f32))
        .collect::<Result<_, _>>()?;
    Ok(Some(samples))
}

#[expect(clippy::cast_precision_loss)]
fn duration(samples: &[f32]) -> f64 {
    samples.len() as f64 / 16_000.0
}

/// The fields that decide what Sigil sends: an intent's type, category, name
/// and data; only the type of chat and rejections.
fn comparable(result: &KodiakResult) -> Value {
    let value = serde_json::to_value(result).unwrap_or(Value::Null);
    let kind = value["type"].clone();
    if kind == "intent" {
        json!({
            "type": kind,
            "category": value["category"],
            "intent": value["intent"],
            "data": value["data"],
        })
    } else {
        json!({ "type": kind })
    }
}

/// A comparable intent without the MECP free text: `parameters.text` and
/// its copy, which the encoder always writes last, at the end of `content`.
fn without_free_text(mut value: Value) -> Value {
    let Some(data) = value.get_mut("data").and_then(Value::as_object_mut) else {
        return value;
    };
    let Some(parameters) = data.get_mut("parameters").and_then(Value::as_object_mut) else {
        return value;
    };
    let text = parameters.remove("text");
    if parameters.is_empty() {
        data.remove("parameters");
    }
    let Some(text) = text else {
        return value;
    };
    let spoken = text
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(Value::String(content)) = data.get_mut("content")
        && let Some(rest) = content.strip_suffix(&spoken)
    {
        *content = rest.trim_end().to_owned();
    }
    value
}

fn outcome(expected: &KodiakResult, actual: &KodiakResult) -> &'static str {
    let (expected_value, actual_value) = (comparable(expected), comparable(actual));
    if expected_value == actual_value {
        return "correct";
    }
    if without_free_text(expected_value) == without_free_text(actual_value) {
        return "text_differs";
    }
    match (expected, actual) {
        (KodiakResult::Chat { .. }, KodiakResult::Intent { .. }) => "false_activation",
        (_, KodiakResult::Intent { .. }) => "wrong",
        (_, KodiakResult::Rejected { .. }) => "rejected",
        (_, KodiakResult::Chat { .. }) => "missed",
    }
}

fn words(text: &str) -> Vec<String> {
    kodiak_intent::tokenize(text)
        .into_iter()
        .map(|token| token.word)
        .collect()
}

/// Word edit distance between a reference and a hypothesis.
fn word_errors(reference: &[String], hypothesis: &[String]) -> usize {
    let mut previous: Vec<usize> = (0..=hypothesis.len()).collect();
    for (i, word) in reference.iter().enumerate() {
        let mut current = vec![i + 1];
        for (j, other) in hypothesis.iter().enumerate() {
            let substitution = previous[j] + usize::from(word != other);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[hypothesis.len()]
}

#[expect(clippy::cast_precision_loss)]
fn score_manifest(
    engine: &Engine,
    manifest: &Path,
    setup: &str,
    json_out: Option<&Path>,
) -> Result<(), Error> {
    let base = manifest.parent().unwrap_or(Path::new("."));
    let mut outcomes: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut errors, mut reference_words) = (0_usize, 0_usize);
    let mut latencies = Vec::new();
    let (mut audio_seconds, mut processing_seconds) = (0.0, 0.0);
    let mut clips = Vec::new();
    for (index, line) in std::fs::read_to_string(manifest)?.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let entry: Value = serde_json::from_str(line)
            .map_err(|error| format!("manifest line {}: {error}", index + 1))?;
        let (Some(wav), Some(text)) = (entry["wav"].as_str(), entry["text"].as_str()) else {
            return Err(format!("manifest line {}: needs \"wav\" and \"text\"", index + 1).into());
        };
        let Some(samples) = read_wav(&base.join(wav))? else {
            println!("{wav}: skipped, not 16 kHz mono PCM");
            continue;
        };
        let seconds = duration(&samples);
        let started = Instant::now();
        let actual = engine.process_audio(&AudioInput::mono_16k(samples))?;
        let elapsed = started.elapsed().as_secs_f64();
        let expected = engine.process_text(&TextInput::new(text));
        let result = outcome(&expected, &actual);
        *outcomes.entry(result).or_default() += 1;
        let reference = words(text);
        let clip_errors = word_errors(&reference, &words(actual.transcript()));
        errors += clip_errors;
        reference_words += reference.len();
        latencies.push(elapsed);
        audio_seconds += seconds;
        processing_seconds += elapsed;
        if result != "correct" {
            println!(
                "{result:>16}  {wav}: said {text:?}, heard {:?} -> {}",
                actual.transcript(),
                kodiak_intent::dataset::label(&actual)
            );
        }
        clips.push(json!({
            "wav": wav,
            "text": text,
            "note": entry["note"],
            "outcome": result,
            "transcript": actual.transcript(),
            "word_errors": clip_errors,
            "expected": expected,
            "result": actual,
            "seconds": seconds,
            "processing_s": elapsed,
        }));
    }
    if clips.is_empty() {
        return Err("the manifest holds no usable clip".into());
    }
    latencies.sort_by(f64::total_cmp);
    let last = latencies.len() - 1;
    // Nearest-rank percentile; the rank stays within the list.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let percentile = |p: f64| latencies[((last as f64) * p).round() as usize];
    let summary = json!({
        "setup": setup,
        "clips": clips.len(),
        "outcomes": outcomes,
        "wer": errors as f64 / reference_words.max(1) as f64,
        "latency_ms": {
            "median": percentile(0.5) * 1000.0,
            "p90": percentile(0.9) * 1000.0,
        },
        "real_time_factor": processing_seconds / audio_seconds,
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    if let Some(path) = json_out {
        let report = json!({ "summary": summary, "clips": clips });
        std::fs::write(path, serde_json::to_string_pretty(&report)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn counts_word_edits() {
        assert_eq!(
            word_errors(&split("two hundred meters"), &split("twenty meters")),
            2
        );
        assert_eq!(word_errors(&split("a b c"), &split("a b c")), 0);
        assert_eq!(word_errors(&split("a b"), &[]), 2);
    }

    #[test]
    fn grades_what_would_be_sent() {
        let engine = Engine::new(DeterministicClassifier::new());
        let text = |t: &str| engine.process_text(&TextInput::new(t));
        let said = text("Kodiak hostile bearing two seven zero two hundred meters");
        assert_eq!(
            outcome(&said, &text("Kodiak Hostel, bearing 270, 200 meters.")),
            "correct"
        );
        assert_eq!(
            outcome(&said, &text("Kodiak hostile bearing 270, 20 meters")),
            "wrong"
        );
        assert_eq!(
            outcome(&said, &text("Kodiak hostile bearing 270")),
            "rejected"
        );
        assert_eq!(outcome(&said, &text("Cody acts hostile")), "missed");
        let report = text("Kodiak safety road blocked, reference alpha one, details north gate.");
        assert_eq!(
            outcome(
                &report,
                &text("Kodiak safety road blocked, reference alpha one, details Northgate.")
            ),
            "text_differs"
        );
        assert_eq!(
            outcome(
                &report,
                &text("Kodiak safety road blocked, reference alpha two, details Northgate.")
            ),
            "wrong"
        );
        let chat = text("we need more water at the camp");
        assert_eq!(
            outcome(&chat, &text("Kodiak urgent need water")),
            "false_activation"
        );
        assert_eq!(
            outcome(&chat, &text("we need more water at camp")),
            "correct"
        );
    }
}
