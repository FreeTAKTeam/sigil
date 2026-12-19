# `shari-diag`: proposed diagnostic application

**Status:** proposal; no code written. **Date:** 2026-12-19.
**Related:** [Feasibility study](../research/shari-feasibility.md) · [Test plan](../testing/shari-hardware-test-plan.md) · [Abstraction](radio-hardware-abstraction.md) · [Backlog](../research/shari-backlog.md)

A small standalone Rust program that proves an SA818 + CM1xx board works on Linux, with no AllStarLink and no Sigil code changes. It is the tool for Gates 1 and 3 of the test plan. Its modules are written so that they can later move into Sigil as the `ShariRadio` backend.

## 1. Placement and build

- A separate crate in `tools/shari-diag/`, with its own `[workspace]` table so it does not join Sigil's workspace. Production `Cargo.toml` and `Cargo.lock` stay untouched.
- Edition 2024, EPL-2.0, `unsafe_code = "forbid"`, clippy pedantic, as Sigil.
- Linux only (`#![cfg(target_os = "linux")]` on the hardware modules); hardware-independent modules compile everywhere so their tests run in CI on Windows too.

```toml
[dependencies]
anyhow = "1"
clap = { version = "4.5", features = ["derive"] }
alsa = "0.12"                       # Apache-2.0/MIT; blocking PCM I/O
hidapi = { version = "2.6", default-features = false, features = ["linux-native-basic-udev"] }  # MIT
serialport = { version = "4.10", default-features = false }   # MPL-2.0; sysfs enumeration
hound = "3.5"                       # already a Sigil dependency
```

`cpal` is the portable alternative to `alsa`. `alsa` is chosen for the diagnostic because it gives exact control of `hw:` channels, rate and period, and has blocking I/O, so there is no callback thread to coordinate with PTT.

## 2. Commands (map to the eight required capabilities)

| # | Capability | Command | What it does |
|---|---|---|---|
| 1 | Discover USB interfaces | `shari-diag discover` | Lists `0d8c:*` / `1209:7388` HID devices (path, PID, chip name), ALSA cards whose sysfs USB parent matches, and USB serial ports with VID/PID. Pairs them by USB parent path, as Dire Wolf does |
| 2 | Report capabilities | `shari-diag caps` | Prints the `Capabilities` record from [abstraction §3.1](radio-hardware-abstraction.md): rates and channels from ALSA hw params, GPIO count from PID, serial present or not, SA818 version |
| 3 | Read and configure | `shari-diag serial probe` · `serial set --freq 435.9950 --bw narrow --sq 1 --ctcss none` · `serial filter --emph 0 --hpf 0 --lpf 0` · `serial volume 6` · `serial rssi [--watch]` | Read is limited to version, RSSI and scan; the SA818 has no read-back of settings. Each write is appended to `shari-diag.state.toml` so the last-written configuration is known |
| 4 | Detect carrier | `shari-diag cos watch [--bit 0x02 --active-low]` | Polls the HID input report every 10 ms; prints edges with timestamps and the raw byte, so the pin and polarity can be found on an unknown board |
| 5 | Capture audio | `shari-diag record out.wav --seconds 30 [--cos-column]` | 48 kHz capture to WAV. Optionally a second WAV channel carries COS as ±0.5, for T-COS-2 alignment. The output feeds `r3akt-sigil bss-wav` and `wav` directly |
| 6 | Synthesise a response | `shari-diag render --text "Command received." --out prompt.wav` | Runs an external TTS program (`piper` by default, configurable command line) as a **separate process**, then resamples to 48 kHz, band-limits to 300–3,000 Hz and normalises to −3 dBFS. No TTS library is linked |
| 7 | PTT and playback | `shari-diag ptt pulse --ms 500` · `ptt off` · `say prompt.wav [--key-up-ms 250 --tail-ms 150 --timeout-ms 5000]` | Keys, plays and unkeys under the safety rules in §4 |
| 8 | Return to receive | `shari-diag loop --reply prompt.wav` | Waits for a carrier, waits for it to end plus `hold_off`, replies, applies `guard`, and listens again. Logs each state transition. It is the half-duplex state machine without speech recognition |

## 3. Modules

```text
tools/shari-diag/src/
  main.rs        clap commands, wiring
  sa818.rs       protocol: command encoding, reply parsing, session over `Read + Write`   (hardware-independent)
  cm1xx.rs       HID report encoding/decoding, chip table by PID                           (hardware-independent)
  keyer.rs       half-duplex state machine over a `Clock`, `Ptt`, `Carrier` and `Player`  (hardware-independent)
  dsp.rs         48 kHz stereo → mono, band-limit, resample, normalise                      (hardware-independent)
  discover.rs    sysfs / hidapi / serialport enumeration and pairing                        (Linux)
  hid.rs         `Ptt` and `Carrier` over hidapi                                            (Linux)
  audio.rs       ALSA capture and `Player`                                                  (Linux)
```

The four hardware-independent modules carry the T-SW-1 to T-SW-7 tests ([test plan §3](../testing/shari-hardware-test-plan.md)). They use traits so the keyer can be tested with a fake clock and fake devices:

```rust
pub trait Ptt { fn set(&mut self, keyed: bool) -> Result<()>; }
pub trait Carrier { fn present(&mut self) -> Result<bool>; }
pub trait Player { fn play(&mut self, samples: &[i16], deadline: Instant) -> Result<()>; }
pub trait Clock { fn now(&self) -> Instant; fn sleep(&self, d: Duration); }
```

## 4. PTT safety, in code

```rust
/// Holds PTT keyed; releases it when dropped, including on unwind.
pub struct Keyed<'a, P: Ptt> { ptt: &'a mut P }

impl<'a, P: Ptt> Keyed<'a, P> {
    pub fn key(ptt: &'a mut P) -> Result<Self> { ptt.set(true)?; Ok(Self { ptt }) }
}
impl<P: Ptt> Drop for Keyed<'_, P> {
    fn drop(&mut self) {
        // Retry once; a release failure is reported by the watchdog.
        if self.ptt.set(false).is_err() { let _ = self.ptt.set(false); }
    }
}
```

Plus, in `hid.rs`:

- **Watchdog.** A second `HidDevice` handle, opened on the same path, is held by a thread. Each `say` arms it with a deadline (`timeout-ms`); if the deadline passes before it is disarmed, it writes PTT-off itself. Two handles to one `hidraw` node are allowed by the kernel **[A]**, which T-PTT-3 confirms.
- **Start-up.** Every command that opens the HID device writes PTT-off first.
- **Signals.** A Ctrl+C handler (`ctrlc`, as Sigil uses) writes PTT-off before exit.
- **Failure.** Any PTT or playback error exits non-zero after the release attempt.
- **SIGKILL.** Not survivable in software (T-PTT-4). The documentation tells the operator that unplugging the USB cable releases PTT.

## 5. Report bytes (from the feasibility study §1.4)

```rust
/// hidapi write: report ID 0, then the CM1xx 4-byte output report.
pub fn gpio_report(pin: u8, on: bool, active_low: bool) -> [u8; 5] {
    let mask = 1u8 << (pin - 1);                // GPIO3 → 0x04
    let level = on != active_low;
    [0x00, 0x00, if level { mask } else { 0 }, mask, 0x00]
}

/// COS from the first byte of the input report (VOLDN = 0x02 by default).
pub fn carrier(report0: u8, bit: u8, active_low: bool) -> bool {
    (report0 & bit != 0) != active_low
}
```

These are written from the documented report layout, not copied from GPL code.

## 6. Out of scope for the diagnostic

No Kodiak, no Sigil pipeline, no LXMF. Speech recognition and BSS decoding are checked by running Sigil's existing `wav` and `bss-wav` commands on `shari-diag record` output.

## 7. Size estimate

About 1,000–1,300 lines including tests **[A]**: sa818 250, cm1xx 80, keyer 250, dsp 150, discover 150, hid 120, audio 150, main 150.
