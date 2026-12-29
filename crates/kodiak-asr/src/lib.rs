//! # kodiak-asr
//!
//! Offline speech recognizers implementing [`kodiak_core::Transcriber`].
//! Every recognizer receives 16 kHz mono `f32` audio and runs on the CPU.
//!
//! | Feature | Backend | Model |
//! |---|---|---|
//! | `whisper` (default) | whisper.cpp via `whisper-rs` | a ggml file such as `ggml-base.en.bin` |
//! | `parakeet` | Sherpa-ONNX offline transducer | a directory with `encoder.int8.onnx`, `encoder.int8.weights`, `decoder.int8.onnx`, `joiner.int8.onnx`, `tokens.txt` |
//!
//! Model paths are always supplied by the caller; this crate has no default
//! locations.
//!
//! Parakeet can also run with beam search and a list of hotwords, phrases the
//! search favours (contextual biasing); see [`ParakeetOptions`] and
//! [`load_parakeet`].

use std::path::Path;

use kodiak_core::{KodiakError, Transcriber};

mod hotwords;

pub use hotwords::{Hotword, PieceTable, parse_hotwords};

/// The hotword list for Kodiak's English command vocabulary.
pub const KODIAK_HOTWORDS_EN: &str = include_str!("../hotwords/kodiak-en.txt");

/// How Parakeet searches for a transcript.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decoding {
    /// Greedy search, the default: fastest, no hotwords.
    Greedy,
    /// Modified beam search keeping `paths` hypotheses; required for hotwords.
    Beam {
        /// Hypotheses kept per frame.
        paths: u16,
    },
}

/// Parakeet settings beyond the model directory.
#[derive(Clone, Debug, PartialEq)]
pub struct ParakeetOptions {
    /// Search method.
    pub decoding: Decoding,
    /// Phrases to favour during beam search.
    pub hotwords: Vec<Hotword>,
    /// Boost per matched word piece for hotwords without their own.
    pub hotwords_score: f32,
}

impl Default for ParakeetOptions {
    /// Greedy search without hotwords, as [`load`] uses.
    fn default() -> Self {
        Self {
            decoding: Decoding::Greedy,
            hotwords: Vec::new(),
            hotwords_score: 1.5,
        }
    }
}

/// Available recognizer backends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    /// whisper.cpp, English.
    #[cfg(feature = "whisper")]
    Whisper,
    /// NVIDIA Parakeet TDT 0.6B v2 INT8, English.
    #[cfg(feature = "parakeet")]
    Parakeet,
}

/// Loads a recognizer.
///
/// # Errors
///
/// Returns [`KodiakError::AsrUnavailable`] when the model is missing or fails to load.
pub fn load(backend: Backend, model: &Path) -> Result<Box<dyn Transcriber>, KodiakError> {
    match backend {
        #[cfg(feature = "whisper")]
        Backend::Whisper => Ok(Box::new(whisper::Whisper::load(model)?)),
        #[cfg(feature = "parakeet")]
        Backend::Parakeet => Ok(Box::new(parakeet::Parakeet::load(model)?)),
    }
}

/// Loads Parakeet with the given search settings.
///
/// # Errors
///
/// Returns [`KodiakError::AsrUnavailable`] when the model is missing or fails
/// to load, when hotwords are given with greedy search, or when no hotword
/// can be written in the model's word pieces.
#[cfg(feature = "parakeet")]
pub fn load_parakeet(
    model: &Path,
    options: &ParakeetOptions,
) -> Result<Box<dyn Transcriber>, KodiakError> {
    Ok(Box::new(parakeet::Parakeet::load_with(model, options)?))
}

/// Threads used per recognizer: available parallelism, capped at four.
fn recognition_threads() -> i32 {
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(4));
    i32::try_from(threads).unwrap_or(1)
}

fn unavailable(message: impl Into<String>) -> KodiakError {
    KodiakError::AsrUnavailable(message.into())
}

fn join_words<'a>(segments: impl IntoIterator<Item = &'a str>) -> String {
    segments
        .into_iter()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(feature = "whisper")]
mod whisper {
    use std::path::Path;

    use kodiak_core::{KodiakError, Transcriber};
    use whisper_rs::{
        FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
    };

    pub struct Whisper {
        state: WhisperState,
        threads: i32,
    }

    impl Whisper {
        pub fn load(path: &Path) -> Result<Self, KodiakError> {
            if !path.is_file() {
                return Err(super::unavailable(format!(
                    "missing local Whisper model {}",
                    path.display()
                )));
            }
            whisper_rs::install_logging_hooks();
            let mut params = WhisperContextParameters::default();
            params.use_gpu(false);
            let context = WhisperContext::new_with_params(path, params).map_err(|error| {
                super::unavailable(format!(
                    "load whisper.cpp model {}: {error}",
                    path.display()
                ))
            })?;
            let state = context.create_state().map_err(|error| {
                super::unavailable(format!("initialize Whisper state: {error}"))
            })?;
            Ok(Self {
                state,
                threads: super::recognition_threads(),
            })
        }
    }

    impl Transcriber for Whisper {
        fn transcribe(&mut self, audio: &[f32]) -> Result<String, KodiakError> {
            let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            params.set_language(Some("en"));
            params.set_n_threads(self.threads);
            params.set_no_context(true);
            params.set_suppress_blank(true);
            params.set_suppress_nst(true);
            params.set_print_special(false);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            params.set_print_timestamps(false);
            self.state
                .full(params, audio)
                .map_err(|error| KodiakError::Asr(format!("Whisper inference: {error}")))?;
            let mut segments = Vec::new();
            for segment in self.state.as_iter() {
                segments.push(
                    segment
                        .to_str_lossy()
                        .map_err(|error| KodiakError::Asr(format!("Whisper segment: {error}")))?
                        .into_owned(),
                );
            }
            Ok(super::join_words(segments.iter().map(String::as_str)))
        }
    }
}

#[cfg(feature = "parakeet")]
mod parakeet {
    use std::path::Path;

    use kodiak_core::{AUDIO_SAMPLE_RATE_HZ, KodiakError, Transcriber};
    use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};

    use crate::{Decoding, ParakeetOptions, PieceTable};

    pub struct Parakeet {
        recognizer: OfflineRecognizer,
        /// Hotwords already split into pieces, for each stream; empty for none.
        hotwords: String,
    }

    impl Parakeet {
        pub fn load(directory: &Path) -> Result<Self, KodiakError> {
            Self::load_with(directory, &ParakeetOptions::default())
        }

        pub fn load_with(directory: &Path, options: &ParakeetOptions) -> Result<Self, KodiakError> {
            let model_file = |name: &str| -> Result<String, KodiakError> {
                let path = directory.join(name);
                if !path.is_file() {
                    return Err(super::unavailable(format!(
                        "missing Parakeet model file {}",
                        path.display()
                    )));
                }
                path.into_os_string()
                    .into_string()
                    .map_err(|_| super::unavailable("Parakeet model path must be valid UTF-8"))
            };
            let mut config = OfflineRecognizerConfig::default();
            config.model_config.transducer = OfflineTransducerModelConfig {
                encoder: Some(model_file("encoder.int8.onnx")?),
                decoder: Some(model_file("decoder.int8.onnx")?),
                joiner: Some(model_file("joiner.int8.onnx")?),
            };
            config.model_config.tokens = Some(model_file("tokens.txt")?);
            config.model_config.model_type = Some("nemo_transducer".into());
            config.model_config.num_threads = super::recognition_threads();
            match options.decoding {
                Decoding::Greedy => {
                    if !options.hotwords.is_empty() {
                        return Err(super::unavailable(
                            "Parakeet hotwords need beam search, not greedy search",
                        ));
                    }
                }
                Decoding::Beam { paths } => {
                    config.decoding_method = Some("modified_beam_search".into());
                    config.max_active_paths = i32::from(paths.max(1));
                    config.hotwords_score = options.hotwords_score;
                }
            }
            let hotwords = if options.hotwords.is_empty() {
                String::new()
            } else {
                let tokens = directory.join("tokens.txt");
                let table = std::fs::read_to_string(&tokens)
                    .map(|text| PieceTable::from_tokens(&text))
                    .map_err(|error| {
                        super::unavailable(format!("read {}: {error}", tokens.display()))
                    })?;
                let (encoded, _skipped) = table.encode(&options.hotwords, options.hotwords_score);
                if encoded.is_empty() {
                    return Err(super::unavailable(
                        "no Parakeet hotword could be written in the model's word pieces",
                    ));
                }
                encoded
            };
            let recognizer = OfflineRecognizer::create(&config).ok_or_else(|| {
                super::unavailable(format!(
                    "load Parakeet TDT v2 from {}: Sherpa-ONNX reports no cause; \
                     see its log output",
                    directory.display()
                ))
            })?;
            Ok(Self {
                recognizer,
                hotwords,
            })
        }
    }

    impl Transcriber for Parakeet {
        fn transcribe(&mut self, audio: &[f32]) -> Result<String, KodiakError> {
            let stream = if self.hotwords.is_empty() {
                self.recognizer.create_stream()
            } else {
                self.recognizer.create_stream_with_hotwords(&self.hotwords)
            };
            let rate = i32::try_from(AUDIO_SAMPLE_RATE_HZ).unwrap_or(16_000);
            stream.accept_waveform(rate, audio);
            self.recognizer.decode(&stream);
            let result = stream
                .get_result()
                .ok_or_else(|| KodiakError::Asr("read Parakeet transcript".into()))?;
            Ok(super::join_words([result.text.as_str()]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_models_are_reported_not_panicked() {
        #[cfg(feature = "whisper")]
        assert!(matches!(
            load(Backend::Whisper, Path::new("no-such-model.bin")),
            Err(KodiakError::AsrUnavailable(_))
        ));
        #[cfg(feature = "parakeet")]
        assert!(matches!(
            load(Backend::Parakeet, Path::new("no-such-directory")),
            Err(KodiakError::AsrUnavailable(_))
        ));
        assert_eq!(join_words([" a  b ", "c"]), "a b c");
    }
}
