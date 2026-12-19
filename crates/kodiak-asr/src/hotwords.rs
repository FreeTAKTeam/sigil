//! Hotwords (contextual biasing) for transducer recognizers.
//!
//! A hotword list is plain text, one phrase per line, with an optional boost
//! after a colon: `bearing :2.0`. Lines starting with `#` are comments.
//!
//! Sherpa-ONNX matches hotwords on the model's own word pieces. Parakeet's
//! model directory ships `tokens.txt` but no `bpe.vocab`, so [`PieceTable`]
//! encodes each word itself with `SentencePiece` BPE merge rules (the lower a
//! piece's id, the earlier it was merged) and passes the phrase to Sherpa-ONNX
//! already split into pieces. Parakeet TDT v2 writes case, so every phrase is
//! offered in lower case, with its first word capitalized, and with every
//! word capitalized.

use std::collections::HashMap;

use kodiak_core::KodiakError;

/// The `SentencePiece` word-start marker.
const WORD_START: char = '\u{2581}';

/// One phrase to boost during beam search.
#[derive(Clone, Debug, PartialEq)]
pub struct Hotword {
    /// Words of the phrase, separated by single spaces.
    pub phrase: String,
    /// Boost per matched piece; `None` uses the recognizer's default.
    pub boost: Option<f32>,
}

/// Parses a hotword list.
///
/// # Errors
///
/// Returns [`KodiakError::AsrUnavailable`] for a boost that is not a positive
/// number, or a line that has a boost but no phrase.
pub fn parse_hotwords(text: &str) -> Result<Vec<Hotword>, KodiakError> {
    let mut hotwords = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (phrase, boost) = match line.rsplit_once(':') {
            Some((phrase, score)) if !score.trim().contains(' ') => {
                let boost: f32 = score.trim().parse().map_err(|_| {
                    crate::unavailable(format!(
                        "hotword line {}: boost {score:?} is not a number",
                        index + 1
                    ))
                })?;
                if !(boost.is_finite() && boost > 0.0) {
                    return Err(crate::unavailable(format!(
                        "hotword line {}: boost must be positive",
                        index + 1
                    )));
                }
                (phrase, Some(boost))
            }
            _ => (line, None),
        };
        let phrase = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
        if phrase.is_empty() {
            return Err(crate::unavailable(format!(
                "hotword line {}: no phrase",
                index + 1
            )));
        }
        hotwords.push(Hotword { phrase, boost });
    }
    Ok(hotwords)
}

/// The word pieces of a `SentencePiece` BPE model, read from `tokens.txt`.
pub struct PieceTable {
    ids: HashMap<String, usize>,
}

impl PieceTable {
    /// Reads `tokens.txt` content: one `<piece> <id>` pair per line.
    #[must_use]
    pub fn from_tokens(text: &str) -> Self {
        let ids = text
            .lines()
            .filter_map(|line| {
                let (piece, id) = line.rsplit_once(' ')?;
                Some((piece.to_owned(), id.trim().parse().ok()?))
            })
            .collect();
        Self { ids }
    }

    /// Splits one word into pieces as `SentencePiece` BPE would, or returns
    /// `None` when a character has no piece.
    #[must_use]
    pub fn encode_word(&self, word: &str) -> Option<Vec<String>> {
        let mut pieces: Vec<String> = std::iter::once(WORD_START)
            .chain(word.chars())
            .map(String::from)
            .collect();
        // The word-start marker merges with the first letter like any piece.
        loop {
            let best = pieces
                .windows(2)
                .enumerate()
                .filter_map(|(index, pair)| {
                    let merged = format!("{}{}", pair[0], pair[1]);
                    self.ids.get(&merged).map(|&id| (id, index, merged))
                })
                .min_by_key(|(id, index, _)| (*id, *index));
            let Some((_, index, merged)) = best else {
                break;
            };
            pieces[index] = merged;
            pieces.remove(index + 1);
        }
        pieces
            .iter()
            .all(|piece| self.ids.contains_key(piece))
            .then_some(pieces)
    }

    /// Encodes hotwords for Sherpa-ONNX's per-stream hotword string: phrases
    /// already split into pieces, separated by `/`, each with its boost.
    /// Returns that string and the phrases that could not be encoded.
    #[must_use]
    pub fn encode(&self, hotwords: &[Hotword], default_boost: f32) -> (String, Vec<String>) {
        let mut lines: Vec<String> = Vec::new();
        let mut skipped = Vec::new();
        for hotword in hotwords {
            let boost = hotword.boost.unwrap_or(default_boost);
            for variant in case_variants(&hotword.phrase) {
                let encoded: Option<Vec<String>> = variant
                    .split(' ')
                    .map(|word| self.encode_word(word).map(|pieces| pieces.join(" ")))
                    .collect();
                match encoded {
                    Some(words) => {
                        let line = format!("{} :{boost}", words.join(" "));
                        if !lines.contains(&line) {
                            lines.push(line);
                        }
                    }
                    None => skipped.push(variant),
                }
            }
        }
        (lines.join("/"), skipped)
    }
}

/// The phrase in lower case, with its first word capitalized, and with every
/// word capitalized, without repeats.
fn case_variants(phrase: &str) -> Vec<String> {
    let lower = phrase.to_lowercase();
    let words: Vec<&str> = lower.split(' ').collect();
    let first = std::iter::once(capitalize(words[0]))
        .chain(words[1..].iter().map(|word| (*word).to_owned()))
        .collect::<Vec<_>>()
        .join(" ");
    let every = words
        .iter()
        .map(|word| capitalize(word))
        .collect::<Vec<_>>()
        .join(" ");
    let mut variants = vec![lower];
    for variant in [first, every] {
        if !variants.contains(&variant) {
            variants.push(variant);
        }
    }
    variants
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKENS: &str = "<unk> 0\n\u{2581}t 1\n\u{2581}th 2\n\u{2581}a 3\nin 4\n\u{2581}the 5\n\
        er 6\n\u{2581}K 7\nod 8\n\u{2581}Kod 9\nia 10\nk 11\n\u{2581} 12\nt 13\nh 14\ne 15\n\
        a 16\ni 17\nn 18\nr 19\nK 20\no 21\nd 22\n\u{2581}k 23\n";

    #[test]
    fn parses_phrases_boosts_and_comments() {
        let hotwords =
            parse_hotwords("# list\nkodiak :2.5\n  two  hundred \n\nhalf a kilometer:1\n").unwrap();
        assert_eq!(
            hotwords,
            vec![
                Hotword {
                    phrase: "kodiak".into(),
                    boost: Some(2.5)
                },
                Hotword {
                    phrase: "two hundred".into(),
                    boost: None
                },
                Hotword {
                    phrase: "half a kilometer".into(),
                    boost: Some(1.0)
                },
            ]
        );
        assert!(parse_hotwords("kodiak :abc").is_err());
        assert!(parse_hotwords("kodiak :-1").is_err());
        assert!(parse_hotwords(" :2").is_err());
    }

    #[test]
    fn merges_pieces_in_id_order() {
        let table = PieceTable::from_tokens(TOKENS);
        assert_eq!(table.encode_word("the").unwrap(), ["\u{2581}the"]);
        assert_eq!(
            table.encode_word("Kodiak").unwrap(),
            ["\u{2581}Kod", "ia", "k"]
        );
        assert_eq!(table.encode_word("zulu"), None);
    }

    #[test]
    fn encodes_case_variants_with_boosts() {
        let table = PieceTable::from_tokens(TOKENS);
        let hotwords = [
            Hotword {
                phrase: "kodiak".into(),
                boost: Some(2.0),
            },
            Hotword {
                phrase: "the".into(),
                boost: None,
            },
        ];
        let (encoded, skipped) = table.encode(&hotwords, 1.5);
        assert!(encoded.contains("\u{2581}Kod ia k :2"));
        assert!(encoded.contains("\u{2581}the :1.5"));
        // "kodiak" in lower case and "The" have letters this table lacks.
        assert_eq!(skipped, ["The"]);
        assert_eq!(
            case_variants("half a kilometer"),
            ["half a kilometer", "Half a kilometer", "Half A Kilometer"]
        );
    }
}
