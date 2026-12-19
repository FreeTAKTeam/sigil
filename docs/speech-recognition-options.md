# Speech recognition options for Kodiak commands

Research and a first measurement, 19 December 2026. The question: is there a local model that recognizes Kodiak commands from NFM radio audio better than Parakeet TDT 0.6B v2 INT8?

## Short answer

No open model available today is clearly more accurate than Parakeet v2 on English for this use. The errors recorded on air (in [kodiak.md](kodiak.md)) are mostly rare command words and numbers: "Cardiac" for "Kodiak", "Alpha" for "half a", "twenty meters" for "two hundred meters". A general-purpose recognizer makes those errors because it does not know the command vocabulary. The cheapest fix is to tell it: beam search with hotwords, which Sherpa-ONNX 2.0.2 (already pinned) supports for Parakeet. The fix with the highest ceiling is fine-tuning Parakeet on radio-band audio.

## Ranked shortlist

| # | Option | Effort | Licence | Status |
|---|---|---|---|---|
| 1 | **Parakeet v2 with beam search and hotwords** | This branch: `kodiak-asr` options and the bench | Parakeet: CC-BY-4.0; Sherpa-ONNX: Apache-2.0; no new dependency | Support read in Sherpa-ONNX's source at tag v2.0.2; measured on synthetic clips only |
| 2 | **Fine-tune Parakeet on NFM audio** | NeMo training on a GPU, then ONNX export with Sherpa-ONNX's NeMo scripts | CC-BY-4.0 allows derived models with attribution | Not tried. Fixes acoustic errors that biasing cannot ("list music" for "list users") |
| 3 | **Second opinion on numbers and commands** | Decode a command clip twice (greedy and biased, or whisper.cpp with a GBNF grammar) and send only when both give the same intent | whisper.cpp and Whisper weights: MIT | `whisper-rs` 0.16 exposes `FullParams::set_grammar` (read in the crate source). Not measured |
| 4 | **Keyword spotter for "Kodiak"** | Sherpa-ONNX KWS (open vocabulary, 3.3M Zipformer, GigaSpeech English), same runtime as Parakeet | Sherpa-ONNX Apache-2.0; model licence not checked | Not tried. Lower priority: biasing already recovered most missed activations below |

Option 3 targets the dangerous case: a well-formed but wrong number ("two hundred" heard as "twenty") passes every parser rule and was once published as a 20 m marker. Two decodes that disagree on the distance would turn that into a rejection.

## Options not recommended now

- **Parakeet TDT 0.6B v3** (25 European languages, Sherpa-ONNX INT8 package exists): same size and speed. Worth testing only if commands in other languages or strong accents matter; better English is not expected (not measured).
- **Moonshine v2** (34M, 123M, 245M parameters; average Open ASR Leaderboard WER 12.0 %, 7.8 %, 6.7 % per its paper, arXiv 2602.12241): much smaller and faster, a good fit for Raspberry Pi class hardware, but not more accurate than Parakeet v2. The paper says only "permissive license"; check each model's terms.
- **Canary 180M Flash, Cohere Transcribe, Qwen3-ASR** (all configurable in `sherpa-onnx` 2.0.2): Sherpa-ONNX hotwords work only with transducers, so none of them can be biased. A dev.to test write-up reports Cohere Transcribe behind Whisper large v3 on 8 kHz phone audio (14.2 % against 13.5 % WER), and it is large.
- **Whisper and its variants** (faster-whisper, distil-whisper, large-v3-turbo): base.en took about 4 s per clip here against 0.5–0.9 s for Parakeet, and Whisper is known to invent text on noise. Keep it only as the grammar-constrained second opinion (option 3).
- **Vosk / Kaldi in grammar mode**: small (about 40 MB English models, Apache-2.0; `vosk` crate MIT) and its output is always in the vocabulary, but its acoustic model is weaker than Parakeet and free-text values (details, nicknames, library searches) cannot be in a fixed grammar. An alternative verifier for option 3; not measured.
- **Picovoice Rhino**: built for exactly this (speech to intent from a grammar, on device; SDK repository Apache-2.0), but every engine needs an AccessKey from Picovoice Console and their commercial terms apply, a vendor-account dependency for an off-grid system. Current pricing could not be read.
- **Noise suppression** (RNNoise, `nnnoiseless` BSD-3-Clause; DeepFilterNet): a 2026 study (arXiv 2605.12107) found that enhancement lowered Parakeet TDT v2 word accuracy from 95.0 % on the noisy input to 89.8 % with the best enhancer. Sigil already de-emphasizes and band-passes 250–3,500 Hz. Add a denoiser only after an A/B on real clips.

## Measurement on synthetic clips

40 utterances (28 commands, 12 ordinary radio sentences including "I saw a kodiak bear" and "Mayday was a great movie") synthesized with a Piper voice, then degraded with ffmpeg in two ways:

- **band**: 300–3,000 Hz, light pink noise, limiter;
- **hard**: 450–2,500 Hz, strong pink and white noise, harder limiter.

Parakeet v2 INT8, 4 threads on the build machine's CPU, `bench --manifest`. Outcomes are what Sigil would send (see the bench's documentation).

| Set | Decoding | Hotword score | Correct | Wrong | False activation | Rejected | Missed | WER | Median latency |
|---|---|---|---|---|---|---|---|---|---|
| band | greedy (today) | – | 37 | 0 | 0 | 3 | 0 | 10.1 % | 188 ms |
| band | beam 4 | – | 37 | 1 | 0 | 2 | 0 | 8.9 % | 300 ms |
| band | beam 4 | 1.0 | 37 | 1 | 0 | 2 | 0 | 5.8 % | 292 ms |
| band | beam 4 | 1.5 | 37 | 0 | 0 | 3 | 0 | 6.2 % | 327 ms |
| band | beam 4 | 3.0 | 35 | 1 | 0 | 4 | 0 | 9.7 % | 321 ms |
| hard | greedy (today) | – | 15 | 0 | 0 | 8 | 17 | 51.4 % | 190 ms |
| hard | beam 4 | – | 16 | 0 | 0 | 7 | 17 | 54.9 % | 304 ms |
| hard | beam 4 | 1.0 | 17 | 0 | 0 | 17 | 6 | 37.0 % | 288 ms |
| hard | beam 4 | 1.5 | 18 | 0 | 0 | 16 | 6 | 35.8 % | 311 ms |
| hard | beam 8 | 1.5 | 18 | 0 | 0 | 17 | 5 | 35.4 % | 572 ms |
| hard | beam 4 | 2.0 | 17 | 0 | 1 | 15 | 7 | 40.9 % | 303 ms |
| hard | beam 4 | 3.0 | 16 | 0 | 0 | 14 | 10 | 50.6 % | 299 ms |

What it shows, with the caveat that a synthetic voice and ffmpeg noise are not an NFM channel:

- **Biasing mostly rescues the activation word.** On the hard set, commands heard as chat fell from 17 to 6 ("Podiac", "Codia", "Korea" became "Kodiak"). Most of them then became rejections rather than correct commands, because the rest of the sentence was still misheard. A rejection sends nothing, so that is safe, but the gain in correct commands is small (15 to 18).
- **Beam search alone does not help**, and beam 8 doubles the latency for no gain.
- **Too much boost hurts.** At 2.0 one chat message became a command; at 3.0 the recognizer inserted hotwords that were never said ("need water" became "Neutral", "four people" became "four hundred o'clock o'clock").
- **Cost:** about 110–140 ms more per clip (median 190 to about 310 ms), real-time factor 0.08 to 0.13.
- The one `wrong` in the band set is "call me Bravo too" for "call me bravo two": a nickname is free text, so the recognizer's spelling is sent as is.
- In both sets Parakeet wrote "bearing two seven zero, two hundred meters" as "bearing 270200 meters", and the parser rejected it. Biasing did not change that; a pause or the word "distance" between bearing and range may.

## Next test

Run the same comparison on recorded radio clips, which is the evidence that counts:

1. Collect the `--save-wav` clips from `transcripts/kodiak-test` whose spoken text is known (the basic card, the poster read-throughs, the live sessions) into a `clips.jsonl` with what was actually said.
2. Run `bench --decoding greedy` and `bench --decoding beam:4 --hotwords kodiak-en --hotwords-score 1.5` (and 1.0) on it.
3. Adopt biasing if `correct` rises while `wrong` and `false_activation` do not.

## Integration notes for Sigil

Not part of this branch:

- Add `[kodiak] decoding = "beam"`, `hotwords = "kodiak-en"` (or a path) and `hotwords_score = 1.5`, and pass them to `kodiak_asr::load_parakeet` where `src/main.rs` builds the transcriber loader. Keep greedy as the default until the recorded clips confirm the gain.
- A two-pass mode limits any effect on chat: decode greedily, and decode again with hotwords only when the first word sounds like the activation word. Hotwords are attached per stream (`create_stream_with_hotwords`), so one loaded model can serve both passes.
- Grow `hotwords/kodiak-en.txt` only with canonical vocabulary words, never with recorded mishearings, and re-run the bench after every change.
