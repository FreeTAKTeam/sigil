# SHARI integration backlog

**Date:** 2026-12-19. Items are ordered by dependency. Nothing after B4 starts before Gate 1 of the [test plan](../testing/shari-hardware-test-plan.md) passes, and no production-code item (B8 onward) starts before Gate 3a.

**Related:** [Feasibility study](shari-feasibility.md) · [Diagnostic](../design/shari-diag.md) · [Abstraction](../design/radio-hardware-abstraction.md) · [Bidirectional design](../design/bidirectional-radio.md)

```mermaid
flowchart LR
    B0 --> B1 --> B4
    B2 --> B3 --> B4
    B4 --> B5 --> B6
    B4 --> B7
    B6 --> B8 --> B9 --> B11
    B7 --> B10
    B9 --> B10 --> B11 --> B12
    B5 --> B13
    B14 -.-> B11
```

| ID | Item | Depends on | Acceptance criteria | Effort [A] |
|---|---|---|---|---|
| **B0** | Confirm the board before buying | — | **Met by the listing (2026-12-19):** CM119B, with power and SA818 programming over USB **[L]**. Order with an external UHF low-pass filter and a 5.1 V ≥ 2 A USB-C supply. Return it if T-USB-1 fails | done |
| **B1** | Receive-path dry run with existing tools | B0, board in hand | T-USB-1, T-AUD-1, T-RX-1 with `lsusb`/`arecord`; a SHARI recording decoded by `r3akt-sigil bss-wav`. Results file written | 1 d |
| **B2** | `shari-diag` hardware-independent modules | — (can start now) | `sa818`, `cm1xx`, `keyer`, `dsp` with T-SW-1 to T-SW-5 and T-SW-7 passing in CI on Windows and Linux; clippy pedantic clean; no `unsafe` | 3 d |
| **B3** | `shari-diag` Linux hardware modules | B2 | `discover`, `hid`, `audio` compile on x86-64 and aarch64 (`cargo build --target aarch64-unknown-linux-gnu`); udev rule documented | 2 d |
| **B4** | **Gate 1** | B1, B3 | T-USB-*, T-SER-1..3, T-AUD-1, T-COS-1, T-RX-1 pass on x86-64 | 1 d |
| **B5** | Receive compatibility study (Gate 2 data) | B4 | T-COS-2, T-RX-2..5 run; recordings stored; decision on Architecture B written into the feasibility study with measured numbers | 2 d |
| **B6** | T-SW-8: BSS through simulated SA818 audio | B2 (can run before B4) | Test in Sigil's `bss.rs` test module (test-only change) quantifying decode margin under 300 Hz HPF, 3 kHz LPF and de-emphasis | 0.5 d |
| **B7** | **Gate 3a/3b** on dummy load | B4 | T-PTT-1..4, T-TX-1..4, T-HD-1..2 pass; PTT-death behaviour documented | 2 d |
| **B8** | Radio abstraction refactor (no behaviour change) | B6, Gate 1 | `radio::Event::Frame` renames `discriminator_audio` to `data_audio` (+ rate) and gains `transmitting`; `RtlSdrRadio` wraps existing code; all existing tests and a `gateway-wav` replay produce byte-identical events | 2 d |
| **B9** | Feedback mapping (`feedback.rs`) | B8 | T-SW-9 table test; publisher and coordinator emit status on bounded channels with `try_send`; feedback records written to the gateway journal; `[feedback] enabled = false` by default changes nothing (replay identical) | 3 d |
| **B10** | `ShariTransmitter` + keyer in Sigil (Architecture A) | B7, B9 | Code moved from `shari-diag`; T-SW-5, T-SW-6 in Sigil; T-HD-3 and T-HD-4 pass with the RTL-SDR as receiver and the SHARI transmitting into a dummy load | 3 d |
| **B11** | Phrase rendering in `setup` | B9 | `setup` renders the phrase set and radio names with an external TTS command, or accepts user WAVs; voice licence and model card recorded in `THIRD_PARTY_NOTICES.md`; missing TTS leaves feedback disabled with a clear message | 1.5 d |
| **B12** | On-air acceptance (Architecture A) | B10, B11, low-pass filter, station ID rule (U6) resolved | T-TX-5 with filter; 20 operator cycles on air at low power, every reply truthful against the journal; zero self-generated events | 1 d |
| **B13** | `ShariReceiver` (Architecture B) — **only if B5 passes** | B5, B8 | COS-gated 48 kHz receive producing `radio::Event`; T-RX-2..5 pass live (not only from recordings); `--radio shari` selects it | 3 d |
| **B14** | RCH command-result investigation (U5) | — | Read RCH source and report whether it returns command results over LXMF, with file and line references. Only if it does: a design for consuming them so "Marker created" becomes truthful | 1 d |
| **B15** | Raspberry Pi 5 appliance validation | B10 (and B13 if adopted) | Test plan §7 passes; CPU and USB power recorded; packaged with `scripts/package-linux.sh` | 2 d |

## Not in the backlog (deliberately)

- SoapySDR backend: no hardware, no need yet.
- Run-time TTS in the Sigil process (phase 2): only if operators need dynamic text beyond names. It would then use the already-linked sherpa-onnx with a lexicon model whose licence is cleared.
- Linking GPL code (Piper, espeak-ng, Dire Wolf, AllStarLink) in any form.
