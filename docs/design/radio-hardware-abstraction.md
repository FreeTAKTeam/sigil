# Radio hardware abstraction

**Status:** design proposal, not implemented. **Date:** 2026-12-19.
**Related:** [SHARI feasibility study](../research/shari-feasibility.md) · [Bidirectional radio design](bidirectional-radio.md) · [SHARI hardware test plan](../testing/shari-hardware-test-plan.md)

This document proposes how Sigil could support more than one kind of radio hardware without changing its processing pipeline. It is deliberately small: one receive interface that Sigil already has in all but name, one optional transmit interface, and a capability record. Nothing here should be merged before the SHARI board has passed the hardware test plan (backlog item B1–B3).

## 1. What exists today

Sigil has one receive backend, the RTL-SDR, and the seam between hardware and processing is already narrow. Everything downstream of [`src/main.rs`](../../src/main.rs) `listen()` consumes `radio::Event` values ([`src/radio.rs:213`](../../src/radio.rs)):

```rust
pub enum Event<'a> {
    Ready,
    Frame {
        open: bool,                               // squelch state of this 20 ms block
        audio: &'a [f32; AUDIO_FRAME_LEN],        // 16 kHz voice, de-emphasised, 250–3,500 Hz
        discriminator_audio: &'a [f32],           // 32 kHz unfiltered, for the BSS modem
        at: DateTime<Utc>,                        // time the block's last sample arrived
    },
    Lost { frames: u64 },                         // blocks lost before the pipeline
}
```

`listen()` forwards each event to `processing::Ingress::push()` or `Ingress::skip()` ([`src/processing.rs:76-130`](../../src/processing.rs)). From there, voice capture, the BSS decoder, correlation, Kodiak and the publisher are hardware-independent. The BSS decoder already accepts any sample rate that Yodel supports (`bss::Decoder::new(sample_rate, …)`, [`src/bss.rs:342`](../../src/bss.rs)); the processing pipeline currently fixes it at `radio::IF_RATE` (32 kHz) for live input.

**Verified (source read):** the only RTL-SDR-specific assumption that crosses the seam is that `discriminator_audio` is 32 kHz. Receiver power diagnostics (`--monitor-power`) stay inside `radio.rs`.

## 2. Requirements

1. Keep the existing pipeline untouched: a new backend produces the same 20 ms frames.
2. Capability discovery, not a lowest common denominator: a receive-only backend does not implement transmission.
3. Half-duplex is a property of the hardware, so the backend reports it; the arbitration policy lives above the backend ([bidirectional-radio.md](bidirectional-radio.md)).
4. No runtime dependency on Asterisk, AllStarLink or a Raspberry Pi.
5. `unsafe_code = "forbid"` stays in the Sigil crate. Libraries that need `unsafe` (cpal, hidapi, serialport) are external crates, as `rtl-sdr-rs` is today.
6. EPL-2.0 compatible dependencies only in the default build. GPL code may only be an opt-in feature (as `librtlsdr` is today) or a separate process.
7. Builds on x86-64 and aarch64 Linux (and keeps building on Windows for the RTL-SDR path).

## 3. Proposed interface

### 3.1 Capabilities

```rust
/// What a radio backend can do. Reported once when it is opened.
pub struct Capabilities {
    pub name: String,                     // "RTL-SDR #0 (R820T)", "SHARI SA818-U (CM119B 0d8c:0012)"
    pub receive: bool,
    pub transmit: Option<TransmitCapabilities>,
    pub tuning: Tuning,
    pub carrier: CarrierDetect,
    pub data_audio: DataAudio,            // what the BSS modem receives
    pub signal_level: bool,               // whether the backend can report channel power
}

pub enum Tuning {
    /// Any frequency in range, retuned in software (RTL-SDR).
    Continuous { min_hz: u32, max_hz: u32 },
    /// Programmed channel; retuning is a slow configuration write (SA818 over serial).
    Channel { min_hz: u32, max_hz: u32, step_hz: u32 },
}

pub enum CarrierDetect {
    /// Sigil measures channel power and decides (RTL-SDR PowerSquelch).
    SoftwarePower,
    /// The radio reports carrier through a pin (SHARI: SA818 squelch → CM119B input).
    Hardware,
}

pub enum DataAudio {
    /// Unfiltered FM discriminator output (RTL-SDR, 32 kHz).
    Discriminator { sample_rate: u32 },
    /// Receiver audio output after the radio's own filters and de-emphasis.
    Receiver { sample_rate: u32, deemphasized: bool },
}

pub struct TransmitCapabilities {
    pub half_duplex: bool,                // true for SA818: no audio while transmitting
    pub max_transmit: Duration,           // hardware or configured limit (TOT)
    pub sample_rate: u32,                 // playback rate the backend accepts
    pub power_levels: Vec<String>,        // ["high", "low"] when the board exposes it, else empty
}
```

`DataAudio` exists because the BSS modem's input differs in kind between backends, and the [feasibility study](../research/shari-feasibility.md) §4 shows that is the main compatibility risk. Recording it lets `--bss-diagnostics` say which input the failing frame came from.

### 3.2 Receive

The receive side keeps today's callback shape, so `processing::run` does not change:

```rust
pub trait Receiver {
    fn capabilities(&self) -> &Capabilities;
    /// Receive until `stopped`, calling `on_event` for every 20 ms block.
    fn receive(
        &mut self,
        stopped: &AtomicBool,
        on_event: &mut dyn FnMut(Event<'_>) -> Result<()>,
    ) -> Result<()>;
}
```

Changes to `radio::Event::Frame`:

- `discriminator_audio` is renamed `data_audio`; its rate comes from `Capabilities::data_audio`, and `processing::run` builds the BSS decoder at that rate instead of `IF_RATE`.
- Any receiver-level field added to `Frame` later must be an `Option`, since a SHARI backend has no channel power to report.
- New field `transmitting: bool`, true for blocks that overlap our own transmission (see §3.4). The voice lane treats such blocks as closed squelch and the BSS lane skips them, so Sigil never transcribes its own voice prompt.

### 3.3 Transmit

```rust
pub trait Transmitter: Send {
    /// Key the transmitter, play `audio` (mono f32 at `TransmitCapabilities::sample_rate`)
    /// and unkey. Must unkey on every return path, including errors and panics
    /// (the implementation holds a guard whose Drop releases PTT).
    fn transmit(&mut self, audio: &[f32], limits: &TransmitLimits) -> Result<TransmitReport>;
}

pub struct TransmitLimits {
    pub key_up_delay: Duration,   // PTT to audio start (SA818 TX settle)
    pub tail: Duration,           // audio end to PTT release
    pub max_duration: Duration,   // hard timeout, never above TransmitCapabilities::max_transmit
}

pub struct TransmitReport { pub keyed_at: DateTime<Utc>, pub released_at: DateTime<Utc>, pub truncated: bool }
```

Transmission is a separate object, not a method on `Receiver`, because:

- the receive loop owns its thread and blocks; transmission is requested from the event coordinator on another thread;
- receive-only backends simply return `None` from `open_transmitter()` — no `unimplemented!()` methods.

### 3.4 Opening a backend

```rust
pub enum Backend { RtlSdr(RtlSdrConfig), Shari(ShariConfig) /*, SoapySdr(SoapyConfig) behind a feature */ }

pub struct Opened {
    pub receiver: Box<dyn Receiver + Send>,
    pub transmitter: Option<Box<dyn Transmitter>>,
    pub duplex: Option<Arc<DuplexState>>,   // shared by both halves when half_duplex
}

pub fn open(backend: &Backend, frequency_hz: u32) -> Result<Opened>;
```

`DuplexState` is a small shared state (atomic flags and a mutex-protected deadline): the transmitter sets `transmitting` before PTT and clears it after release plus a guard time; the receiver reads it to fill `Frame::transmitting`. The policy that decides *when* to call `transmit` (channel clear, hold-off, queueing) is in the [bidirectional design](bidirectional-radio.md), not in the backend.

## 4. Backends

### 4.1 `RtlSdrRadio` (receive only)

Wraps today's `radio::open`, `radio::Nfm` and `radio::receive` without behaviour change.

| Capability | Value |
|---|---|
| `receive` | true |
| `transmit` | `None` |
| `tuning` | `Continuous` (24–1,766 MHz for R820T; the driver decides) |
| `carrier` | `SoftwarePower` |
| `data_audio` | `Discriminator { sample_rate: 32_000 }` |
| `signal_level` | true |

### 4.2 `ShariRadio` (receive and transmit)

Three independent USB functions behind one board (see [feasibility study](../research/shari-feasibility.md) §1 for which are verified):

| Function | Linux interface | Rust crate | Used for |
|---|---|---|---|
| USB audio (CM119B) | ALSA PCM `hw:CARD=Device` or by-id name | `cpal` (ALSA host) | RX capture, TX playback |
| HID (CM119B) | `/dev/hidrawN` | `hidapi` (`linux-native` backend) | PTT (GPIO output), COS (input) |
| SA818 UART | `/dev/ttyUSBn` / `/dev/ttyACMn` (USB-serial) or none | `serialport` | Frequency, CTCSS, squelch, filters, volume |

| Capability | Value |
|---|---|
| `receive` | true |
| `transmit` | `Some { half_duplex: true, max_transmit: configured, sample_rate: 48_000, power_levels: board-dependent }` |
| `tuning` | `Channel { 400–480 MHz per SA818 UHF datasheet }` — the advertised 420–450 MHz is narrower and must be measured. Retuning is a serial write, impossible if the board's serial and audio need opposite USB-C orientations (feasibility §1.2) |
| `carrier` | `Hardware` (COS) |
| `data_audio` | `Receiver { sample_rate: 48_000, deemphasized: true/false per AT+SETFILTER }` |
| `signal_level` | false (optionally `RSSI?` polled over serial, 0–255 in 1 dB steps, when the serial port is reachable during operation) |

Receive chain: capture 48 kHz from ALSA in 20 ms periods (960 samples), downmix to mono, then

- `audio` (voice lane): band-pass 250–3,500 Hz and decimate 48→16 kHz, reusing the same `sdr_dsp` FIR helpers `VoiceAudio` uses. No de-emphasis (the SA818 applies it unless disabled).
- `data_audio` (BSS lane): the 48 kHz samples as received, or decimated to 32 kHz so existing `--bss-capture` recordings and tests stay comparable. Which one is better is a hardware-test question (T-RX-4).
- `open`: COS state sampled once per block from the HID input report, with the same `ATTACK_FRAMES`/`HANGOVER_FRAMES` behaviour applied downstream by `capture.rs`.
- `at`: the time the ALSA period was read.
- `Lost`: from ALSA xrun recovery (cpal reports `StreamError`); the backend counts lost periods and reports whole blocks, as the RTL-SDR reader does for USB drops.

### 4.3 `SoapySdrRadio` (optional, later)

For SDR transceivers (HackRF, LimeSDR, ADALM-Pluto) through SoapySDR. Capabilities come from the driver at runtime (`Device::list_channels(Direction::Tx)`, frequency ranges, full-duplex support). It would reuse `radio::Nfm` for receive and need a new FM modulator for transmit.

**Not recommended for the first iteration:** SoapySDR is a C++ library loaded through bindings (extra native dependency on both targets), SDR transmitters need external filtering to be spectrally clean at low cost, and none of the hardware is owned. Keep it as a feature-gated backend if a use case appears.

## 5. Library evaluation

| Library | Role | Fit | Notes |
|---|---|---|---|
| `cpal` / `alsa` | ALSA capture/playback | Good | Both need `libasound2-dev` at build time and `libasound2` at run time on x86-64 and aarch64. `cpal` selects devices by `description()`/`id()`; set `BufferSize::Fixed`. The `alsa` crate gives exact `hw:` period and channel control and blocking I/O, which suits the keyer; CM1xx playback is likely stereo-only, so write the mono prompt to both channels. Start with `alsa` on Linux. |
| `hidapi` | CM119B GPIO (PTT, COS) | Good | Use `default-features = false, features = ["linux-native-basic-udev"]`: pure-Rust hidraw, no libusb or libudev, and the kernel keeps `snd-usb-audio` bound to the audio interfaces. Reports are 5 bytes with a leading report ID 0. Needs a udev rule for non-root access to `/dev/hidraw*`. |
| `serialport` | SA818 configuration | Good | 9600 8N1 line protocol. Build with `default-features = false` to drop the `libudev` dependency if USB enumeration by VID/PID is not needed. |
| `soapysdr` | Alternative SDR transceivers | Defer | Bindings to a native C++ library; see §4.3. |

Versions, licences and URLs are in the [feasibility study](../research/shari-feasibility.md) §5 and are verified there.

## 6. Configuration

A new optional table; absence keeps today's RTL-SDR behaviour exactly.

```toml
[radio]
backend = "shari"              # "rtl-sdr" (default) | "shari"

[radio.shari]
audio_device = "hw:CARD=Device,DEV=0"   # or a cpal device-name substring
hid_path = ""                  # empty: first 0d8c:* device with a HID interface
serial_port = ""               # empty: no SA818 configuration at start
ptt_gpio = 3                   # CM1xx GPIO number driving PTT
cos_input = "volume_down"      # HID input byte 0, bit 0x02 (AllStarLink default)
cos_active_low = true          # AllStarLink carrierfrom = usbinvert
bandwidth = "narrow"           # SA818 BW: narrow (12.5 kHz) | wide (25 kHz)
squelch = 1                    # SA818 SQ 0–8
filters = { emphasis = true, high_pass = true, low_pass = true }
```

Frequencies come from the existing `--frequency` argument and `[gateway]` settings so the two backends stay interchangeable.

## 7. What not to build now

- No generic "radio plugin" system, dynamic loading or async trait. Two concrete backends behind an enum are enough.
- No attempt to make `Transmitter` work for RTL-SDR (it cannot transmit).
- No SoapySDR backend until there is hardware and a need.
- No changes to `processing.rs`, `capture.rs`, `correlation.rs` or the publisher beyond the `data_audio` rate and the `transmitting` flag.

## 8. Fact status

| Statement | Status | Confidence |
|---|---|---|
| The `radio::Event` stream is the only hardware seam | Verified in source | High (95%) |
| The BSS decoder works at any Yodel-supported rate | Verified in source (`bss_wav` uses native WAV rate) | High (90%) |
| SHARI-type USB boards expose audio and HID on one CM1xx and serial on a separate USB-serial chip | Verified for the PiXX; user reports for the Aursinc clone; genuine PiHat uses the Pi UART instead | Medium (65%) |
| A 48 kHz receiver-audio input decodes BSS as well as the 32 kHz discriminator | **Requires hardware** (T-RX-4) | Unknown |
| COS timing is fast enough not to truncate trailing BSS bursts | **Requires hardware** (T-RX-3) | Unknown |
