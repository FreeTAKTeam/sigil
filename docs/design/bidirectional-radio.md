# Bidirectional radio: spoken feedback to operators

**Status:** design proposal, not implemented. **Date:** 2026-12-19.
**Related:** [SHARI feasibility study](../research/shari-feasibility.md) · [Radio hardware abstraction](radio-hardware-abstraction.md) · [SHARI hardware test plan](../testing/shari-hardware-test-plan.md)

Sigil today only listens. This design adds one thing: after Sigil has processed a transmission, it keys a transmitter on the same channel and speaks a short, truthful status phrase. It assumes a half-duplex transmitter such as the SHARI SA818 board; the transmitter abstraction is in [radio-hardware-abstraction.md](radio-hardware-abstraction.md).

## 1. Principles

1. **Never claim more than Sigil knows.** Each phrase maps to a state Sigil has recorded, not to what it expects to happen.
2. **One reply per operator transmission, at most.** The channel is shared; feedback must not become traffic.
3. **Never talk over anyone**, including the operator's own trailing BSS burst.
4. **Never hear itself.** Audio received while or just after Sigil transmits is discarded before voice capture and BSS decoding.
5. **Fail silent and unkeyed.** Any fault releases PTT and disables transmission; reception continues.

## 2. What Sigil knows, and when

The facts below were verified in the current source.

| Moment | Where in the code | What is known |
|---|---|---|
| Carrier ends | `capture.rs` clip completes after 300 ms of closed squelch | A transmission happened |
| Attribution settles | `processing.rs` `Coordinator::settle`, up to `trailing_id_gap_ms` (3 s default) after the carrier, because the VR-N76 sends its BSS ID 1–2.5 s after voice | Which radio spoke, or why that is unknown |
| Recognition completes | `processing.rs` `Coordinator::complete` ([line 719](../../src/processing.rs)) | Kodiak's result: chat, intent or rejection. An empty transcript writes no event at all |
| Event written | `Coordinator::persist` → `gateway_*.json` | The event the publisher will act on |
| Publisher plans it | `publisher.rs` `Status` ([line 165](../../src/publisher.rs)) | `Queued`, `Ignored` (Kodiak rejection or missing position/heading), `NoMessage`, `PolicyRejected` |
| Message sent | `Status::AwaitingProof` | Handed to Reticulum, no proof yet |
| Proof received | `Status::TransportConfirmed` | An LXMF delivery proof from the hub's destination |
| Gave up | `Status::Expired` | Seven days without proof |

**What Sigil does not know (verified):** the publisher sends RCH commands, MECP events and markers as field-9 / field-3 messages and never processes a reply. A delivery proof means the hub's LXMF destination received the message; it does not mean RCH accepted, authorised or executed it. Whether RCH sends any command result back over LXMF has not been checked in RCH's source and is listed as an open question.

## 3. Phrase mapping

The requested outcome table, mapped to the states above. Phrases are prefixed with the radio's registered display name when attribution succeeded ("Corvo, message delivered."), so operators sharing a channel know whose transmission is meant.

| Outcome | Phrase | Sigil state that triggers it | Truthful today? |
|---|---|---|---|
| Command unrecognized | "Please repeat your command." | Kodiak `Rejection`, or `Status::Ignored` because a required position/heading was missing | Yes |
| Message delivered | "Message delivered." | `Status::TransportConfirmed` within the feedback window | Yes: means *delivered to the hub* |
| Message queued | "Message queued for delivery." | `Status::Queued` or `AwaitingProof` when the feedback window closes | Yes |
| Command failed | "Unable to execute command." | `Status::PolicyRejected`, a `processing_failure` for this clip, or no sender identity for an intent | Yes |
| Command accepted | "Command received." | Kodiak `Intent`, before delivery is known | Yes, but see §3.1 |
| Command executed | "Marker created." | Requires a result from RCH | **No.** Sigil receives no execution result. Until it does, say "Marker sent." on `TransportConfirmed` |
| Not identified (added) | "Station not identified." | Attribution failed (`unresolved_reason`) and `unidentified_sender` is off, so nothing is published | Yes |

### 3.1 One reply, not two

Speaking "Command received" and later "Message delivered" doubles channel use. The default policy is a single reply per transmission:

1. When Kodiak finishes, wait up to `delivery_window` (default 8 s) for the publisher to report `TransportConfirmed`, `PolicyRejected` or `Ignored`.
2. Speak the phrase for the best state reached: delivered/sent, failed, or else "queued for delivery".
3. Later state changes are not announced (an option `announce_late_delivery` can be added later if operators ask).

A rejection is spoken without waiting, because no delivery follows.

### 3.2 Chat versus commands

Chat (speech that is not a command) also produces a delivery state. Whether chat gets feedback is a setting (`feedback.chat = "errors" | "all" | "none"`, default `errors`: only unrecognised/failed), because a busy net would otherwise hear "message delivered" after every sentence.

## 4. Half-duplex state machine

One `Keyer` thread owns the transmitter. The receive thread keeps running throughout; the state machine decides what its frames mean.

```mermaid
stateDiagram-v2
    [*] --> Listening
    Listening --> Busy: COS open (or squelch open)
    Busy --> Listening: COS closed
    Listening --> HoldOff: reply queued and channel clear
    HoldOff --> Busy: COS opens (reply stays queued)
    HoldOff --> Keying: clear for hold_off
    Keying --> Speaking: key_up_delay elapsed
    Speaking --> Tail: audio finished
    Tail --> Guard: PTT released
    Keying --> Fault: PTT write fails
    Speaking --> Fault: playback error or max_duration reached
    Tail --> Fault: PTT release fails
    Guard --> Listening: guard elapsed
    Fault --> Listening: PTT released, transmitter disabled
```

| Parameter | Default | Why |
|---|---|---|
| `hold_off` | `trailing_id_gap_ms` + 500 ms = 3.5 s | The operator's radio keys again 1–2.5 s after voice to send BSS ([architecture](../architecture.md)); transmitting earlier collides with it. Reset whenever carrier reappears |
| `key_up_delay` | 250 ms | SA818 transmitter and the listener's squelch need time to open; measure in T-TX-3 |
| `tail` | 150 ms | Avoid clipping the last syllable |
| `max_duration` | 10 s | Hard limit; longest phrase is about 3 s |
| `guard` | 500 ms | SA818 receiver recovery and squelch tail after unkey; measure in T-HD-2 |
| `max_wait` | 30 s | A reply that cannot be sent within 30 s of being queued is dropped as stale |
| `min_interval` | 5 s | Never two replies closer than this |

Queue rules: at most one queued reply per radio; a newer reply for the same radio replaces the older one; replies are dropped after `max_wait`.

### 4.1 Not hearing itself

- While `Keying`, `Speaking`, `Tail` and `Guard`, the backend marks frames `transmitting = true` ([abstraction §3.2](radio-hardware-abstraction.md)). The voice lane treats them as closed squelch and the BSS lane does not decode them, so no clip and no BSS packet is produced from them.
- With the hybrid architecture (RTL-SDR receives, SHARI transmits) the SDR **will** hear Sigil's own transmission at full strength, probably overloading the dongle: transmitters in the same room have saturated it in earlier tests. The same `transmitting` flag is set on SDR frames from the shared `DuplexState`, and the guard must also cover the SDR's AGC/overload recovery. Antenna separation matters; see the feasibility study §3.
- Sigil's own prompts never carry a BSS burst, so they cannot be attributed to a radio even if masking failed. A test (T-HD-3) checks that no clip is produced during a reply.

### 4.2 Transmission timeouts and PTT safety

PTT is a latched CM1xx GPIO output: if Sigil stops without clearing it, the transmitter stays keyed. Defences, in order:

1. **RAII guard.** `transmit()` creates a guard after setting PTT; its `Drop` writes PTT off. Covers errors and panics that unwind.
2. **Watchdog thread.** A separate thread with its own HID handle releases PTT when `now > keyed_at + max_duration`, even if playback is blocked in the audio driver.
3. **Start-up and shutdown.** Sigil writes PTT off when it opens the HID device and in its Ctrl+C handler. The Linux service unit adds `ExecStopPost=r3akt-sigil-shari ptt off`.
4. **Fault latch.** Any failed PTT write or playback error moves to `Fault`: one more PTT-off attempt, then the transmitter is disabled until restart and the error is logged as a `processing_failure` event.
5. **Hardware.** Whether the SA818 or the SHARI board has a hardware transmit timeout is unknown (feasibility §1, requires hardware). Do not rely on one.

A process killed with SIGKILL or a kernel panic bypasses 1–3. That residual risk is why transmission must be opt-in (`[feedback] enabled = false` by default) and tested on a dummy load first.

## 5. Speech synthesis

Recommendation, detailed in the [feasibility study](../research/shari-feasibility.md) §5:

1. **Phase 1: pre-rendered phrases.** The fixed phrase set and each registered radio's display name are synthesised once (at `setup` and when a radio is registered) into 48 kHz WAV files under the data directory. At run time Sigil only plays audio: no TTS engine in the receive process, no latency, deterministic output that can be listened to and checked before going on air. Operators can replace any WAV with a recorded voice.
2. **Phase 2 (only if needed): run-time synthesis** with sherpa-onnx's `OfflineTts`, which Sigil already links for Parakeet ASR. Its 2.x library no longer contains espeak-ng, so a lexicon-based model (Kokoro or Matcha) keeps the binary free of GPL code; the model's own licence must be cleared first (feasibility §5.1).

Phase 1 WAVs are generated by an external program at setup time, for example Piper (GPL-3.0, run as a separate process, never linked) with a public-domain or CC0 voice such as `en_US-ljspeech` or `en_US-joe`. `en_US-lessac` is excluded: its training corpus forbids commercial use.

Audio is normalised to a fixed peak (−3 dBFS) and band-limited to 300–3,000 Hz before playback so the SA818's deviation stays inside the narrowband channel; the playback level is calibrated once against a deviation meter or a second receiver (T-TX-4).

## 6. Integration points

Minimal changes, behind `[feedback] enabled`:

| Component | Change |
|---|---|
| `processing.rs` `Coordinator::complete` | Send `(event_id, radio display name, Kodiak result kind)` on a bounded channel to the feedback worker |
| `publisher.rs` status updates (`AwaitingProof`, `TransportConfirmed`, `PolicyRejected`, `Ignored`) | Send `(event_id, status)` on a bounded channel; `try_send`, never block publishing |
| New `feedback.rs` | Joins the two streams by event ID, applies §3, enqueues a reply for the keyer |
| New `keyer.rs` | The §4 state machine; owns the `Transmitter` and the shared `DuplexState` |
| `radio.rs` / backends | Set `Frame::transmitting` from `DuplexState` |

Gateway events gain a `feedback` record (`queued`, `spoken`, `dropped` with reason), so every transmission Sigil makes is auditable in the same journal as what it received.

## 7. Regulatory and operational notes (not legal advice)

- Automatic transmissions on amateur frequencies are subject to station identification and remote/automatic-control rules that differ by country (Canada: ISED RBR-4 and RIC-3). A configurable station ID (callsign appended to replies or sent at the required interval) is needed before on-air use; the exact rule must be checked by the licensee. This is an unresolved question, not a design detail.
- The SA818 board is not type-approved for licence-free services; use it only where the operator's amateur licence covers it.
- All transmit tests start on a dummy load (test plan §5).

## 8. Fact status

| Statement | Status | Confidence |
|---|---|---|
| Sigil receives no command-execution result from RCH | Verified in Sigil source; RCH behaviour unverified | High (90%) for Sigil |
| `TransportConfirmed` is the only state that justifies "delivered" | Verified in source | High (90%) |
| A 3.5 s hold-off avoids colliding with trailing BSS | Engineering assumption from VR-N76 timing in the architecture doc | Medium (70%) |
| PTT stays latched if the process dies | Engineering assumption about CM1xx GPIO behaviour | Medium (70%); T-PTT-4 |
| Pre-rendered phrases are sufficient for phase 1 | Engineering judgement | High (80%) |
