# SHARI SA818 hardware test plan

**Date:** 2026-12-19. **Status:** plan; nothing has been run.
**Related:** [Feasibility study](../research/shari-feasibility.md) · [Diagnostic application](../design/shari-diag.md) · [Bidirectional design](../design/bidirectional-radio.md) · [Backlog](../research/shari-backlog.md)

## 1. Scope

This plan validates three things for an SA818 + CM1xx USB board (SHARI-type) on Ubuntu x86-64 without a Raspberry Pi:

1. It works with Linux's own drivers: ALSA audio, `hidraw` for PTT and COS, and USB serial for SA818 configuration.
2. Its receive audio preserves voice for recognition, and BSS identity and GPS for attribution.
3. It can transmit a short prompt safely and return to receive.

The plan has two kinds of test, kept separate:

- **Hardware-independent tests** (§3) run in CI with no board attached.
- **Hardware tests** (§4–§6) need the board. Each one maps to a finding in the feasibility study.

## 2. Equipment and safety

| Item | Purpose |
|---|---|
| Ubuntu 24.04 x86-64 PC, then Raspberry Pi 5 | Hosts |
| The SA818 board, a data-capable USB-C cable, and a powered USB hub or 5 V ≥ 2 A USB-C supply | DUT |
| **50 Ω dummy load, ≥ 2 W, SMA** | All transmit tests until Gate 3 |
| 30 dB SMA attenuator, ≥ 2 W | Coupling the DUT to a test receiver |
| USB power meter (inline) | T-PWR-1 |
| RTL-SDR (Sigil's current receiver) | Reference receiver and spectrum view |
| VR-N76 (verified BSS radio), second BSS radio if available | Signal sources |
| UHF low-pass filter (≥ 1 W, cutoff ≈ 500 MHz) | Required before any on-air transmission |
| Second receiver or deviation meter | T-TX-4 |

**Safety rules:**

- No transmission into an antenna until Gate 3 passes. Users report the Aursinc clone has no low-pass filter.
- Every transmit test runs under the diagnostic's hard timeout (default 5 s).
- The tester keeps a hand on the USB cable, ready to unplug it. Unplugging is the PTT kill switch.
- Transmit only on a frequency and power covered by the operator's licence.

## 3. Hardware-independent tests (no board, run in CI)

| ID | Test | Method | Pass |
|---|---|---|---|
| T-SW-1 | SA818 command encoding | Unit tests: `DMOSETGROUP` formatting (frequency `435.9950`, BW, CTCSS `0000`/`0012`, DCS `023N`), `SETFILTER`, `SETVOLUME`; range checks (400–480 MHz, SQ 0–8, volume 1–8) | Byte-exact strings with CRLF; out-of-range rejected |
| T-SW-2 | SA818 reply parsing | Parse `+DMOCONNECT:0`, `+DMOSETGROUP:1`, `RSSI=123`, `S=0`, `+VERSION:SA818_V4.0`, garbage, and timeout | Typed result or a typed error; never a panic |
| T-SW-3 | SA818 session over a fake port | Run the protocol against an in-memory `Read + Write` double that scripts replies, including delays and missing replies | Waits for each reply; times out at 1 s |
| T-SW-4 | CM1xx report encoding | PTT on/off for GPIO 1–8, both polarities; COS decode for active-low and active-high | `[0,0,data,mask,0]`; COS bit `0x02` of byte 0 |
| T-SW-5 | Keyer state machine | Simulated clock and COS. Covers: carrier during hold-off; reply expiry (`max_wait`); `min_interval`; playback error; PTT write error; `max_duration`; panic in playback | PTT-off is issued on every path; fault latches; no transmission while COS is open |
| T-SW-6 | Self-masking | Feed the pipeline frames flagged `transmitting` that contain speech and a BSS burst | No clip, no BSS event |
| T-SW-7 | Receive conversion | Synthetic 48 kHz stereo tones → mono 16 kHz voice block and data audio | Block length 320 at 16 kHz; 250–3,500 Hz pass band within 1 dB |
| T-SW-8 | BSS on simulated SA818 audio | Modulate a BSS packet with Yodel (as `processing.rs` tests do), then apply 300 Hz high-pass, 3 kHz low-pass and 750 µs de-emphasis, and add noise; decode | Decodes at the SNR Sigil's current test uses; record the twist margin |
| T-SW-9 | Feedback mapping | Table test: Kodiak result × publisher status × timing → phrase or silence | Matches [bidirectional §3](../design/bidirectional-radio.md); "delivered" only on `TransportConfirmed` |

T-SW-8 is the cheapest early signal on BSS compatibility. It is not a substitute for T-RX-4.

## 4. Gate 1: bench, receive only, no transmission

| ID | Test | Method | Pass | Feasibility ref |
|---|---|---|---|---|
| T-USB-1 | Enumeration, both cable orientations | `lsusb`, `lsusb -t`, `dmesg`, `aplay -l`, `arecord -l`, `ls /dev/hidraw* /dev/ttyUSB* /dev/ttyACM*`; repeat with the USB-C flipped | Record which functions appear in each orientation. Audio + HID (`0d8c:*`) **must** appear in at least one | §1.1–1.2 |
| T-USB-2 | Simultaneous functions | Is there an orientation, or a USB-C↔C cable, where audio, HID and serial all appear together? | Recorded (either answer is acceptable; Architecture A needs serial only at setup) | §1.2 |
| T-PWR-1 | Current draw | USB meter: idle, receive with audio, then (in Gate 3) TX low and high | Recorded. Idle and RX ≤ 500 mA on a PC port | §1.3 |
| T-SER-1 | Serial handshake | `shari-diag serial probe`: `AT+DMOCONNECT`, `AT+VERSION` | Correct replies within 1 s | §1.6 |
| T-SER-2 | Configuration writes | Set group (435.9950 MHz, 12.5 kHz, no tones, SQ 1), volume 6, each `SETFILTER` combination | `:0` replies; effect checked in T-RX-* | §1.6 |
| T-SER-3 | Persistence | Configure, unplug for 10 s, replug, receive the test channel without reconfiguring | Settings survive a power cycle | §1.2 |
| T-AUD-1 | ALSA formats | `arecord --dump-hw-params` / `aplay --dump-hw-params` on `hw:`; mixer controls via `amixer -c N contents` | Record channels and rates; capture works at 48 kHz once the mic is unmuted | §1.7 |
| T-COS-1 | COS pin and polarity | `shari-diag cos watch` while the VR-N76 keys up 10 times | One clean transition per key-up; bit and polarity recorded | §1.4 |
| T-COS-2 | COS and squelch latency | Record the audio and COS state together; compare the carrier start on the RTL-SDR with the COS edge, at SQ 0, 1, 3 | Latency recorded. Count the BSS preamble flags that survive | §1.5 |
| T-RX-1 | Audio level | Receive a 1 kHz tone at 3 kHz deviation (VR-N76 or a signal generator), set volume and ALSA capture gain | Peak −6 to −3 dBFS with no clipping | — |
| T-RX-2 | Voice recognition | Read the same 20 Kodiak phrases on the VR-N76. Record SHARI audio with `arecord` and the RTL-SDR in parallel, then run `r3akt-sigil wav` on both | SHARI word error not worse than RTL-SDR by more than 5 points | §3 |
| T-RX-3 | BSS through squelch | 20 voice + trailing-BSS transmissions at SQ 1 with COS gating; `r3akt-sigil bss-wav` on the recording | ≥ 19/20 relative to the RTL-SDR | §4 |
| T-RX-4 | BSS filter matrix | As T-RX-3 at SQ 0, for each `SETFILTER` combination (8) and each data rate (48 kHz native, 32 kHz) | Best combination ≥ 19/20; record all | §4 |
| T-RX-5 | GPS fields | Compare decoded latitude, longitude, altitude, speed and heading with the RTL-SDR decode of the same packets | Identical payload hex | §4 |

**Gate 1 passes** if T-USB-1, T-SER-1 (in some orientation), T-AUD-1, T-COS-1 and T-RX-1 pass.

**Gate 2** (adopting Architecture B) additionally needs T-RX-2 through T-RX-5.

All of T-RX-2 to T-RX-5 run with existing Sigil commands on WAV recordings. No Sigil code changes are needed.

## 5. Gate 3a: transmit on a dummy load

| ID | Test | Method | Pass |
|---|---|---|---|
| T-PTT-1 | PTT keys and unkeys | DUT into the dummy load via a 30 dB attenuator tap, or the RTL-SDR at a distance. `shari-diag ptt pulse --ms 500` | Carrier visible for 500 ms ± 50 ms; PTT polarity recorded |
| T-PTT-2 | Timeout | `shari-diag ptt hold --ms 20000 --timeout-ms 3000` | Carrier ends at 3 s ± 0.1 s |
| T-PTT-3 | Error paths | Kill the audio device mid-playback (unbind with `aplay` busy), and panic injection (diag `--inject-panic`) | Carrier ends within 100 ms; diag exits non-zero |
| T-PTT-4 | Process death | Key up, then `kill -9` the diag | **Expected to stay keyed** (latched GPIO). Measure; verify that `shari-diag ptt off` and unplugging both clear it. Record the result for the service-unit design |
| T-TX-1 | Playback | `shari-diag say "Command received."` (pre-rendered WAV) into the dummy load; receive on the RTL-SDR via the attenuator and record | Prompt intelligible in the recording; `r3akt-sigil wav` transcribes it |
| T-TX-2 | Power | Power meter, or calibrated RTL-SDR level, at both power settings if the board has a switch | Recorded vs the claimed 0.5–1 W |
| T-TX-3 | Key-up delay | Vary `key_up_delay` 0–500 ms; check whether the start of the prompt is clipped at the receiver | Smallest unclipped delay + 100 ms margin |
| T-TX-4 | Deviation | Calibrate playback level so that voice peaks reach about 2.5 kHz deviation on a 12.5 kHz channel (deviation meter or SDR FM measurement) | ≤ 2.5 kHz peak; level recorded in config |
| T-TX-5 | Spectrum | RTL-SDR spectrum view at 2f and 3f (872 and 1,308 MHz) with and without the external low-pass filter | Harmonics recorded; on-air use only with the filter |

## 6. Gate 3b: half-duplex behaviour

| ID | Test | Method | Pass |
|---|---|---|---|
| T-HD-1 | Channel-busy wait | `shari-diag loop`: queue a reply while the VR-N76 is transmitting | No key-up while COS is open; reply after `hold_off` |
| T-HD-2 | Guard after unkey | Record SHARI receive audio for 2 s after unkey | Squelch-tail/recovery length recorded; `guard` set above it |
| T-HD-3 | No self-capture | Full loop (receive → recognise → reply). Confirm no clip or BSS event is produced from Sigil's own transmission, with both the SHARI and the RTL-SDR as receiver | Zero self-generated events in 20 cycles |
| T-HD-4 | Trailing-BSS protection | Operator voice + trailing BSS 1–2.5 s later | Reply never starts before the BSS burst ends; attribution intact |
| T-HD-5 | Endurance | 2 h with a transmission every 60 s on a dummy load; monitor temperature and current | No stuck PTT, no xruns lost unnoticed, board temperature recorded |

Gate 3 passes when §5 and §6 pass. Then, with the low-pass filter fitted and station identification configured, repeat T-TX-1 and T-HD-3 on air at low power.

## 7. Raspberry Pi 5

Repeat T-USB-1, T-SER-1, T-AUD-1, T-COS-1, T-RX-3, T-PTT-1, T-PTT-2 and T-HD-3 on a Pi 5 running 64-bit Raspberry Pi OS or Ubuntu. Also record CPU load with Parakeet running during T-HD-3 (`pidstat -u 1`), and USB power behaviour with the board powered separately.

## 8. Results record

Store results in `docs/testing/results/shari-YYYYMMDD.md`. Include the board identification (`lsusb -v` excerpt, SA818 version), config, recordings (WAV + `--bss-capture`) and pass/fail per ID. Recordings that become fixtures follow the BSS acceptance checklist in [bss-radio-compatibility.md](../bss-radio-compatibility.md).
