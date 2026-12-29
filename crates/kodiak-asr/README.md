# kodiak-asr

Offline speech recognizers for R3AKT Kodiak. They implement `kodiak_core::Transcriber` and take 16 kHz mono `f32` audio.

| Feature | Backend | Model, passed by the caller | Licence |
|---|---|---|---|
| `whisper` (default) | whisper.cpp via `whisper-rs` 0.16 | a ggml file, for example [`ggml-base.en.bin`](https://huggingface.co/ggerganov/whisper.cpp) | whisper.cpp: MIT; Whisper weights: MIT |
| `parakeet` | Sherpa-ONNX 2.0.2 offline transducer | directory with `encoder.int8.onnx`, `encoder.int8.weights`, `decoder.int8.onnx`, `joiner.int8.onnx` and `tokens.txt` ([download](https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2)) | Sherpa-ONNX: Apache-2.0; [Parakeet TDT 0.6B v2](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2): CC-BY-4.0 |

Building whisper.cpp needs CMake and libclang (`LIBCLANG_PATH`). On Windows, keep the build directory path short. The `parakeet` feature ships `onnxruntime.dll`, `onnxruntime_providers_shared.dll` and `sherpa-onnx-c-api.dll`, which must sit next to the executable.

To time recognition plus classification with the model loaded once:

```bash
cargo run --release -p kodiak-asr --features parakeet --example bench -- parakeet <model-dir> clip.wav
```

## Beam search and hotwords (Parakeet)

`load_parakeet` takes `ParakeetOptions`: `Decoding::Beam { paths }` switches Sherpa-ONNX to modified beam search, and `hotwords` lists phrases the search favours (contextual biasing), each with an optional boost. Sherpa-ONNX 2.0.2 supports both for NeMo TDT transducers. The model directory has no `bpe.vocab`, so `PieceTable` splits each hotword into Parakeet's word pieces from `tokens.txt` with SentencePiece BPE merge order; on 336 words from test clips it matched the model's own pieces every time. Each phrase is offered in lower case and capitalized, because Parakeet writes case.

`KODIAK_HOTWORDS_EN` (`hotwords/kodiak-en.txt`) is a first list for the Kodiak vocabularies: canonical words only, never a recorded mishearing. On synthetic clips a boost of about 1.5 helped; 2 already turned one chat message into a command, and 3 made the recognizer insert hotwords that were never said ("need water" became "Neutral"). Measure before raising it.

Hotwords are experimental and not recommended for Sigil yet. On 32 recorded test-card clips (phone and radio, 19 December 2026) they gave no gain over greedy (23 correct against 24, WER 16.4–18.1 % against 17.7 %) and cost about 200–250 ms more per clip. They fixed only the activation word, which the classifier already accepts. In clips that end in silence, as radio clips do, they made Parakeet repeat or invent words ("three hundred meters northwest, three hundred meters northwest"). Trim silent tails to about 50 ms before any hotword pass.

## Benchmark on labelled clips

```bash
cargo run --release -p kodiak-asr --features parakeet --example bench -- \
  --decoding beam:4 --hotwords kodiak-en --hotwords-score 1.5 \
  --manifest clips.jsonl --json report.json parakeet <model-dir>
```

`clips.jsonl` holds one `{"wav": "clip.wav", "text": "what was said"}` per line, paths relative to the manifest, 16 kHz mono PCM (the WAVs `--save-wav` writes), scaled as Sigil scales them. The expected Kodiak result is the result of the reference text, so only the spoken words need labelling. Each clip is graded by what Sigil would send: `correct`, `text_differs` (the right MECP report with different free text, such as "Northgate" for "north gate"), `wrong` (a different command), `false_activation` (a command from chat), `rejected` (nothing sent) or `missed` (a command sent as chat). The summary adds WER, median and 90th-percentile latency and the real-time factor. Run the same manifest with `--decoding greedy` for the current behaviour.

The model comparison behind these options, and results on synthetic and recorded radio clips, are in [docs/speech-recognition-options.md](../../docs/speech-recognition-options.md).
