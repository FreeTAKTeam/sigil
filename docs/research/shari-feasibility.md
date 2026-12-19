# Feasibility study: SHARI SA818 board as a bidirectional radio for Sigil

**Date:** 2026-12-19. **Status:** desk study; no hardware has been tested.
**Related:** [Bidirectional radio design](../design/bidirectional-radio.md) · [Radio hardware abstraction](../design/radio-hardware-abstraction.md) · [Hardware test plan](../testing/shari-hardware-test-plan.md) · [Diagnostic application](../design/shari-diag.md) · [Implementation backlog](shari-backlog.md)

## Summary

| Question | Answer | Confidence |
|---|---|---|
| Can the board in ASIN B0BPGS755Q run on a PC without a Raspberry Pi? | **Probably yes.** The genuine Kits4Hams SHARI PiHat takes power and the SA818 serial line from the Pi header, but this listing is not that board. The listing describes the Aursinc-type board: it connects to "two USB ports" for "power supply, Allstar signal interaction and radio module programming", not to the header UART. Whether audio and serial work at the same time on a PC is still unknown | Medium-high (75%) |
| Can Linux key it and read carrier without AllStarLink? | Yes, if it uses a C-Media CM1xx chip: PTT and COS are plain HID reports that Dire Wolf already drives through `hidraw` | High (85%) |
| Can SA818 audio feed Sigil's BSS decoder? | Probably: 1,200-baud Bell 202 AFSK decodes through the SA818 with Dire Wolf when filters are bypassed and squelch is off. BSS on the SA818 has not been tested | Medium (65%) |
| Can SA818 audio replace the RTL-SDR for voice recognition? | Probably, after level calibration | Medium (70%) |
| Can a native Rust stack do it? | Yes: `cpal` or `alsa`, `hidapi`, `serialport`; all EPL-compatible licences | High (85%) |
| Offline TTS without GPL in the Sigil binary? | Yes: pre-rendered phrases, or sherpa-onnx (already linked; its 2.x library no longer contains espeak-ng) with a lexicon-based model | High (80%) |
| Recommended architecture | **A (hybrid)** first; B only after the receive tests pass | High (80%) |
| **Recommendation** | **CONDITIONAL GO** (see §9) | — |

## Legend

Each finding carries one tag:

- **[V] Verified.** Read in a primary source: schematic, datasheet, source code, the designer's documents, or Sigil's own code. The source is cited.
- **[A] Engineering assumption.** Reasoned from verified facts; not observed.
- **[U] Unresolved.** No reliable source found.
- **[L] Listing claim.** Stated by the seller of the board; not verified in a schematic or on the board.
- **[H] Requires hardware.** Only the physical board can answer it; each one maps to a test in the [test plan](../testing/shari-hardware-test-plan.md).

---

## 1. Hardware investigation

### 1.1 Which board is ASIN B0BPGS755Q?

- amazon.ca and amazon.com returned HTTP 503 to automated fetches. The listing text was supplied on 2026-12-19 and is summarised below. Seller claims are tagged **[L] Listing claim**: what the seller states, not verified in a schematic or on the board.
- **[L]** The listing claims:

  | Topic | Claim |
  |---|---|
  | Audio chip | "Cmedia CM119B" |
  | Radio | "Nice RF SA818", 420–450 MHz, 500–1,000 mW, 1 W default |
  | Connection to the Pi | "connects to two USB ports of Raspberry Pi 2/3/4/5 to realize power supply, Allstar signal interaction and radio module programming" |
  | Power | A "newly added 5V 1–1.5A USB-C power port"; "requiring a stable 5.1–5.2 VDC"; also "draws 5V power from the Raspberry Pi" |
  | LEDs | POWER, USB audio (blinking), COS, PTT |
  | Software | ASL3 commands `sa818-menu` and `sa818`. The latter matches the [0x9900/SA818](https://github.com/0x9900/SA818) tool name **[A]**; it tries `/dev/serial0` then `/dev/ttyUSB0` **[V]** |
  | Output filter | Not mentioned |
- **[V]** "SHARI" is a design by **N8AR, Kits4Hams** ([kits4hams.com/shari-pihat](https://kits4hams.com/shari-pihat); setup guide v2.00 p.22, [PDF](https://kits4hams.com/wp-content/uploads/2024/04/SHARI-PiHat-Allstar-Node-Setup-Procedure-Version-2.00.pdf)).
- **[V]** Several boards carry the name:

| Board | Audio chip | SA818 serial | Power | Pi needed? | Source |
|---|---|---|---|---|---|
| Kits4Hams **SHARI PiXX** (Pi3U, Pi3V, Pi4U, Pi4V) | "CM119A … equivalent of the DINAH" | Second USB plug with a USB-serial converter, `/dev/ttyUSB0` | USB | **No** (two USB plugs) | wb2osz, [SHARI and Dire Wolf](https://raw.githubusercontent.com/wb2osz/direwolf-doc/main/SHARI-and-Dire-Wolf.pdf) p.1–2 |
| Kits4Hams **SHARI PiHat** (current, Rev K) | CM108B | Pi primary UART, `ttyAMA0`, header pins 8 and 10 | Pi header | **Yes** | Setup guide p.6 and p.14; [product page](https://kits4hams.com/shari-pihat) |
| **Aursinc "SHARI PiHat"** (Amazon B0BXPBRKQZ) | CM119B | Reportedly over USB, on the same USB-C as audio (see below) | "5V 1-1.5A USB-C port" | **Probably not** | [specpicks listing](https://specpicks.com/product/B0BXPBRKQZ); ASL forum threads below |
| HotSpotRadio-USB (not SHARI-branded) | CM119B | Over USB | USB bus | No | [hotspotradios.com](https://hotspotradios.com/hotspotradio-usb) |

- **[A]** This is the Aursinc design (or a sibling), not the Kits4Hams PiHat. The listing's CM119B, 1 W, USB-C power and wording ("two USB ports … power supply, Allstar signal interaction and radio module programming") match the Aursinc listing. The Kits4Hams PiHat has a CM108B, 120–300 mW output, header power and the Pi UART.
- **[A]** Programming over a Pi *USB* port means the SA818 serial line reaches the host through a USB-serial chip, not the header UART. Everything the board needs therefore arrives over USB, which is the condition for using it on a PC.
- **[U]** Two points are unclear:
  - "Two USB ports" fits the forum report of two USB connectors on the board, but only one cable included. Whether both functions work together is still open (§1.2).
  - "Draws 5V power from the Raspberry Pi" may mean USB power or the header pins. The board is not plugged onto the header in USB use, so the header pins would carry nothing.
- **Confirm on arrival** with `lsusb` (test T-USB-1).

### 1.2 Pi independence

- **[V]** Genuine Kits4Hams PiHat: the SA818 UART is wired to the Pi's GPIO UART ("the Raspberry Pi primary UART is used … ttyAMA0 … TX (pin 8) and RX (pin 10)", setup guide p.14), and power comes from the header. **Without a Pi it cannot be configured or powered without rework.** NO-GO for this variant on a PC.
- **[V, user reports only]** Aursinc clone, from AllStarLink forum users:
  - "There are two USB connectors… But there's a single USB cable included" ([thread 22194](https://community.allstarlink.org/t/will-this-sa818-device-integrate-with-asl3/22194)).
  - "It is not a proper USB-C implementation… You flip the USB-C… depending on what you want to do" ([thread 24712](https://community.allstarlink.org/t/newbe-allstar-link-aursinc-shari-pi-hat-install/24712)).
  - The same thread also says the serial port "should be /dev/ttyAMA0", which contradicts the USB claim.
- **[A]** If the "flip" report is right, the CM119B and the USB-serial chip sit on different USB-C data pairs. One cable can then reach only one of them, so you program the SA818 in one orientation and run audio, PTT and COS in the other. This is acceptable for Sigil: the SA818 keeps its settings, so serial is only needed for setup ([§1.6](#16-sa818-serial-protocol)). **[H]** T-USB-1 and T-USB-2.
- **[U]** No SHARI or Aursinc schematic was found. groups.io/g/shari returned 402; hamprojects.info did not resolve. The USB-serial chip (CH340, CP2102 or other) is unknown.
- **[U]** No report was found of any SHARI variant running on an x86 PC. Dire Wolf on the PiXX used only ALSA and `hidraw`, which are not Pi-specific **[A]**.

### 1.3 USB and power

- **[V]** Aursinc: "Add a 5V 1-1.5A USB-C port" (listing). **[L]** The B0BPGS755Q listing makes the same claim, and asks for a stable 5.1–5.2 V supply; it says most AllStar node faults are power faults. HotSpotRadio-USB is bus-powered.
- **[A]** At 1 W RF out, the SA818 draws roughly 0.5–0.7 A at 5 V (inferred from the module datasheet supply range and typical efficiency; not measured). That exceeds the 500 mA a USB 2.0 port is required to supply. Use a powered hub or a separate USB-C supply. **[H]** T-PWR-1 measures it.
- **[H]** Whether a PC USB-A to USB-C cable carries data in both orientations, and which function appears in which (T-USB-1).

### 1.4 CM1xx HID: PTT and COS

All references are GPL-2.0 code, read for behaviour only; no code is copied.

- **[V]** USB IDs: VID `0x0d8c`; PIDs CM108 `000c`, CM108B `0012`, CM108AH `013c`, CM119 `0008`, CM119A `013a`, CM119B `0013`. HID is interface 3 (AllStarLink [`res_usbradio.h` L38–55](https://github.com/AllStarLink/app_rpt/blob/master/include/asterisk/res_usbradio.h)). Dire Wolf's list adds `0x0d8c` PIDs 0x0008–0x000f and 0x0139, plus AIOC `1209:7388` ([`cm108.c`](https://github.com/wb2osz/direwolf/blob/master/src/cm108.c)).
- **[V]** Output report (set GPIO): `[0x00, data, direction_mask, 0x00]`, where 1 = output. Through `hidraw`/`hidapi`, prefix the report ID 0, which gives 5 bytes: `[0x00, 0x00, data, mask, 0x00]`. Dire Wolf notes that writing 4 bytes fails with `EPIPE` (`cm108.c` L952–958). ASL sends the 4-byte form through a libusb SET_REPORT and sleeps 3 ms first (`res_usbradio.c` L313–331).
- **[V]** GPIO *n* uses `mask = 1 << (n-1)`. CM108B has GPIO 1, 3 and 4 only; CM119B has 8 (`cm108.c` L196–223).
- **[V]** AllStarLink default pin map ("dudeusb", `chan_simpleusb.c` `hidhdwconfig()` L673–683):

  | Signal | Pin | Bit |
  |---|---|---|
  | PTT | GPIO3 | mask `0x04`, output byte 1 |
  | COS | VOLDN | input byte 0, `0x02`, active-low (`keyed = !(buf[0] & 0x02)`, L1347) |
  | CTCSS | VOLUP | input byte 0, `0x01` |

  It polls every 50 ms.
- **[V]** SHARI PTT is GPIO3: Dire Wolf on a PiXX logged "Using /dev/hidraw0 GPIO 3 for channel 0 PTT control" (wb2osz PDF p.3).
- **[V]** SHARI settings used in ASL: `carrierfrom = usbinvert` (COS on VOLDN, active-low) and `ctcssfrom = no` (forum 22194). On the Kits4Hams PiHat, the COS **LED** is driven from GPIO4 (`cop,62,GPIO4:1/0`, setup guide p.21).
- **[A]** Mapped to `hidapi`:

  | Action | Call |
  |---|---|
  | PTT on | `write(&[0, 0, 0x04, 0x04, 0])` |
  | PTT off | `write(&[0, 0, 0x00, 0x04, 0])` |
  | COS | `read_timeout()` on the input report; carrier is present when `buf[0] & 0x02 == 0` |

- **[H]** On the actual board: PTT polarity, COS pin and polarity, whether COS follows the SA818 squelch pin (T-PTT-1, T-COS-1).
- **[A]** The kernel binds `snd-usb-audio` to the audio interfaces and `usbhid` to interface 3, so `hidraw` and ALSA work at the same time. Dire Wolf depends on this. AllStarLink's libusb path detaches the kernel driver; `hidraw` does not need to.
- **[A]** PTT is a latched GPIO. If the process dies while keyed, the transmitter stays keyed until something clears it or the board loses power. **[H]** T-PTT-4. **[U]** Whether the SA818 or the board has a hardware transmit timeout.

### 1.5 COS and squelch timing

- **[V]** wb2osz recommends SA818 squelch 0 for data, because the squelch opening clips the start of a burst (PDF p.5–8).
- **[A]** This conflicts with using COS as Sigil's squelch. With SA818 squelch 0, COS is permanently active, or COS reflects nothing. Options:
  1. Squelch 1–2 with COS. Simplest, but it risks clipping the start of the trailing BSS burst: the VR-N76 re-keys 1–2.5 s after voice ([architecture](../architecture.md)), and the squelch must open again for it.
  2. Squelch 0 with software squelch. Noise power in the band above voice is unavailable because of the SA818 low-pass filter, so poll `RSSI?` over serial instead. That needs the serial port during operation, which conflicts with a split USB-C ([§1.2](#12-pi-independence)).
  3. Squelch 0 with an audio-energy or BSS-preamble detector. The most work.

  **[H]** T-COS-2 measures the squelch-open latency and how many BSS preamble flags survive. Sigil needs 3 flags for a voice mask (developer guide, "BSS decoding"); the VR-N76's preamble length on air is unknown.

### 1.6 SA818 serial protocol

Source: NiceRF programming manual and module datasheet V3.4, mirrored in [0x9900/SA818/docs](https://github.com/0x9900/SA818/tree/main/docs). All entries below are **[V]**.

- **Port settings:** 9600 8N1, 3.3 V TTL, CRLF line ends. Wait for each reply before sending the next command.

| Command | Reply | Meaning |
|---|---|---|
| `AT+DMOCONNECT` | `+DMOCONNECT:0` | Handshake |
| `AT+DMOSETGROUP=BW,TXF,RXF,TXsub,SQ,RXsub` | `+DMOSETGROUP:0` | BW 0 = 12.5 kHz, 1 = 25 kHz; frequencies as `435.9950`; squelch 0–8; sub-tone `0000` none, `0001`–`0038` CTCSS, `023N`/`023I` DCS |
| `AT+DMOSETVOLUME=1..8` | `+DMOSETVOLUME:0` | Receive audio level |
| `AT+SETFILTER=emph,hpf,lpf` | `+DMOSETFILTER:0` | 1 = bypass |
| `AT+SETTAIL=0\|1` | — | Squelch tail elimination |
| `RSSI?` | `RSSI=0..255` | 1 dB steps |
| `S+<freq>` | `S=0` signal / `S=1` none | Scan |
| `AT+VERSION` | `+VERSION:SA818_V4.0` | Firmware version |

- **There is no command to read settings back.** AllStarLink docs agree ([sa818modules](https://allstarlink.github.io/adv-topics/sa818modules)). "Read radio parameters" in the diagnostic is therefore limited to version, RSSI and scan; configuration is write-only and must be recorded on Sigil's side.
- **Frequency:** UHF module 400–480 MHz; VHF 134–174 MHz.
- **Power:** "High/low power is optional 500mW-1W" via pin 7 (H/L), **hardware only**; there is no serial command.
- **Pins:** PTT pin 5 (0 = TX), PD pin 6 (0 = sleep), AF_OUT pin 3, MIC_IN pin 18.
- **Kits4Hams factory settings:** 446.100 MHz, CTCSS 110.9, squelch 1, volume 6, all filters enabled (setup guide p.13–14).
- **Reference tool:** [0x9900/SA818](https://github.com/0x9900/SA818) `sa818.py`, **BSD-2-Clause**, so its logic may be reused with attribution. It tries `/dev/serial0` then `/dev/ttyUSB0` (L59), at 9600 baud with `\r\n` line ends (L48–52).
- **[V]** wb2osz found that `SETFILTER` does not behave as documented: "the first parameter controls low pass filter, rather than the documented de-emphasis", and "the other two parameters don't have any effect". A sharp high-pass below about 300 Hz remained with every filter "off" (PDF p.5–8).
- **[H]** The firmware on the purchased board, and its actual `SETFILTER` behaviour (T-SER-2, T-RX-4).
- **[A]** The advertised 420–450 MHz is the board's filter or marketing range, not the module's. 435.995 MHz, Sigil's test channel, is inside both ranges.

### 1.7 Audio through ALSA

- **[V]** The PiXX's CM119A appears as a standard USB audio card; Dire Wolf used `plughw` (wb2osz PDF). The CM1xx microphone input starts **muted** and must be unmuted in `alsamixer`. The SA818 AF output feeds the CM1xx mic input; the CM1xx speaker output feeds the SA818 MIC_IN.
- **[V]** AllStarLink's `simpleusb.conf` notes "CM119B devices are hard coded to rxboost 20dB attenuator removed".
- **[A]** CM1xx playback is usually stereo only at 48 kHz, so open `hw:` with 2 channels and duplicate the mono sample, or use `plughw:`. **[H]** T-AUD-1.

## 2. Existing Sigil implementation

All entries in this section are **[V]**, read in the repository; line references are to `main` at `c1c6c93`.

| Area | Implementation | Reuse for SHARI |
|---|---|---|
| SDR reception | `src/radio.rs`: RTL-SDR at 1.024 MS/s through `rtl-sdr-rs` (default, MPL-2.0) or `librtlsdr-rs` (GPL, opt-in). A dedicated USB reader thread produces 20 ms blocks | Unchanged in Architecture A |
| FM demodulation | `radio::Nfm`: decimate ÷32 to 32 kHz, DC block, 6.25 kHz channel filter, `PowerSquelch`, `FmDemod`. `VoiceAudio` applies 750 µs de-emphasis and a 250–3,500 Hz band-pass, then decimates to 16 kHz | The SA818 does all of this in hardware. SHARI needs only `VoiceAudio`-style band-pass and decimation from 48 kHz |
| Hardware seam | `radio::Event::{Ready, Frame, Lost}` feeds `processing::Ingress` (`main.rs` `listen()`) | A SHARI receiver produces the same events ([abstraction](../design/radio-hardware-abstraction.md)) |
| Voice capture | `capture.rs`: squelch-driven clips (attack 2 blocks, hangover 300 ms) | Reused; `open` comes from COS |
| Speech recognition | Kodiak (`crates/kodiak-*`): Parakeet TDT v2 through **sherpa-onnx 2.0.2** (default) or whisper.cpp | Reused unchanged |
| Radio identity and GPS | `bss.rs`: Yodel Bell 202 AFSK demodulator, NRZI, Sigil's own HDLC framer, CRC-16/X.25, BSS TLV parse (sender `0x20`, location `0x25`, 1/30,000° units). It decodes the **raw, un-de-emphasised discriminator** at 32 kHz | Reused. Input changes from discriminator to SA818 AF output ([§4](#4-bss-compatibility-of-sa818-audio)) |
| Attribution | `correlation.rs`: voice ↔ trailing BSS within `trailing_id_gap_ms` (3 s) | Reused. The feedback hold-off must respect this gap |
| Command recognition | Kodiak returns chat, intent or rejection; Sigil never acts on a rejection | Feedback source |
| Fabric/LXMF | `publisher.rs`: per-radio identities, signed messages, delivery states `Queued → AwaitingProof → TransportConfirmed`, or `PolicyRejected`, `Ignored`, `NoMessage`, `Expired` | Feedback source. It **does not read replies from RCH** |
| Offline WAV paths | `bss-wav` decodes BSS from any WAV at a Yodel-supported rate (`main.rs` `bss_wav`); `gateway-wav` replays a recording through the full pipeline | **First hardware test needs no new code:** record SHARI audio with `arecord`, then run `bss-wav` |
| Packaging | `scripts/package-linux.sh` handles x86-64 and aarch64 | Reused |

Also verified: Sigil's shipped `sherpa-onnx-c-api` library (2.0.2) contains the string "espeak-ng is no longer used. Language is determined by the lexicon", and points Piper-style models to "an external phonemizer (e.g. piper_phonemize)". This bears on §5.

## 3. Architectures

### Architecture A: hybrid (RTL-SDR receives, SHARI transmits)

```mermaid
flowchart LR
    RF((Channel)) --> SDR[RTL-SDR] --> P[Existing pipeline: BSS + Kodiak + publisher]
    P --> F[Feedback + keyer]
    F -->|PTT HID, 48 kHz audio| SH[SHARI SA818] --> RF
    F -. transmitting flag .-> SDR
```

### Architecture B: integrated (SHARI receives and transmits)

```mermaid
flowchart LR
    RF((Channel)) <--> SH[SHARI SA818]
    SH -->|48 kHz AF + COS| P[Existing pipeline: BSS + Kodiak + publisher]
    P --> F[Feedback + keyer] -->|PTT + audio| SH
```

### Comparison

| Criterion | A: hybrid | B: integrated |
|---|---|---|
| Functional coverage | Everything Sigil does today, plus feedback. The receive path is unchanged and already verified with the VR-N76 | Feedback plus receive on one channel. Loses `--monitor-power` channel-power diagnostics and continuous retuning. Receive is half-duplex, so nothing is heard while transmitting (acceptable) |
| BSS / GPS compatibility | **Unchanged** (raw discriminator) **[V]** | **Unverified.** Depends on SA818 filters, de-emphasis and squelch timing **[H]**. Dire Wolf decodes APRS through it with filters bypassed **[V]** |
| Hardware cost **[A]** | RTL-SDR (owned) + SA818 board, about US$100–135 + second antenna | SA818 board only, about US$100–135 |
| CPU **[A]** | Today's SDR DSP (1.024 MS/s I/Q) + ASR; transmit adds playback only | About 21× fewer input samples (48 kS/s audio); no channel filtering or demodulation. ASR dominates either way |
| Memory **[A]** | Unchanged + about 1 MB of prompts | Slightly less (no I/Q buffers) |
| Implementation complexity | Low: keyer, HID PTT, playback, `transmitting` flag. No serial needed after setup | Medium: also capture, COS, resampling, squelch strategy and data-audio rate, and BSS revalidation |
| Self-interference | The SDR hears its own 1 W transmission at close range. It will overload, as transmitters in the same room have in earlier tests, and must be masked. At very short antenna spacing the dongle's input could be overdriven; keep the antennas several metres apart, or transmit at low power **[A]** | None: SA818 receive is muted while transmitting |
| x86-64 / ARM64 portability | Good: all crates build for both; native deps are `libasound2` and (optionally) `libudev` | Same |
| Standalone appliance (Pi 5) | Two radios, two antennas, more USB power | One board, one antenna. Simpler appliance, **if** BSS works |

**Recommendation [A, 80%]:** build A first. It delivers the feedback use case without touching the verified receive path, and needs only PTT and playback. Run B's receive tests (T-RX-*) in parallel using recordings, at no code cost (§2, `bss-wav`). Adopt B for the appliance only if BSS and voice pass on SA818 audio.

## 4. BSS compatibility of SA818 audio

- **[V]** BSS is Bell 202 AFSK at 1,200 baud with 1,200/2,200 Hz tones, inside the voice band, so it passes the SA818's 300 Hz–3 kHz audio path (§1.6).
- **[V]** Sigil decodes BSS from the un-de-emphasised discriminator. Its developer guide records that a de-emphasised profile run in parallel recovered no packet the raw decoder missed. It does not record whether the de-emphasised profile missed any.
- **[A]** With SA818 de-emphasis active (if `SETFILTER` can't turn it off, §1.6), 2,200 Hz arrives about 5–6 dB below 1,200 Hz. Dire Wolf tolerates such twist; Yodel's tolerance is not documented **[U]**.
- **[A]** Squelch latency could cut the trailing burst's preamble (§1.5); this is the larger risk.
- **[H]** T-RX-3 and T-RX-4. Record VR-N76 voice + BSS through the SHARI at several `SETFILTER`/squelch combinations with `arecord`, decode with `r3akt-sigil bss-wav`, and compare against the RTL-SDR decoding the same transmissions. **Pass criterion:** at least 19 of 20 BSS packets decoded on SHARI audio for every packet the RTL-SDR decoded.

## 5. Libraries

All entries below are **[V]**, from crates.io metadata, repository licence files or docs.rs, read 2026-12-19.

| Crate | Version (date) | Licence | Native deps | Use |
|---|---|---|---|---|
| [`cpal`](https://github.com/RustAudio/cpal) | 0.18.2 (2026-08-16) | Apache-2.0 | `libasound2-dev` / `libasound2` | Capture and playback. Device naming is now `description()`/`id()`. Set `BufferSize::Fixed`; ALSA defaults can be very deep. Under PipeWire/Pulse, ALSA `default` may be busy |
| [`alsa`](https://github.com/diwic/alsa-rs) | 0.12.2 (2026-12-09) | Apache-2.0 / MIT | same | Alternative: blocking `io_i16`, exact period and channel control. Fits a half-duplex keyer better |
| [`hidapi`](https://github.com/ruabmbua/hidapi-rs) | 2.6.7 (2026-08-27) | MIT | none with `linux-native-basic-udev` | PTT and COS. `write()` takes the report ID as the first byte. Use `default-features = false, features = ["linux-native-basic-udev"]`: pure Rust, trivial to cross-compile |
| [`serialport`](https://github.com/serialport/serialport-rs) | 4.10.1 (2026-09-08) | MPL-2.0 | `libudev` unless `default-features = false` (then sysfs enumeration, VID/PID still filled) | SA818 configuration. The README says it is "looking for maintainers" |
| [`soapysdr`](https://github.com/kevinmehall/rust-soapysdr) | 0.5.1 (2026-05-05) | BSL-1.0 OR Apache-2.0 | `libsoapysdr-dev` 0.8 + modules | Deferred. TX capable (`tx_stream`), but the README warns of driver-module bugs, and TX SDRs need filtering and a PA |

Licence fit: Apache-2.0, MIT, BSL-1.0 and MPL-2.0 (used unmodified) are all compatible with EPL-2.0 distribution **[A]**. There is no existing Rust CM108 crate; the `hidraw` crate is GPL-2.0 and must be avoided **[V, search]**.

### 5.1 Offline text-to-speech

| Option | Licence | Verdict |
|---|---|---|
| Piper, [rhasspy/piper](https://github.com/rhasspy/piper) | MIT, **archived 2025-10-06** **[V]** | Superseded |
| Piper, [OHF-Voice/piper1-gpl](https://github.com/OHF-Voice/piper1-gpl) | **GPL-3.0-or-later**, embeds espeak-ng **[V]** | Never in-process. Acceptable as a separate tool that pre-renders WAVs, or as a subprocess |
| [espeak-ng](https://github.com/espeak-ng/espeak-ng) | GPL-3.0-or-later **[V]** | Same |
| `piper-rs` 0.2.0 | MIT, but depends on `espeak-rs` (binds espeak-ng) and pins `ort =2.0.0-rc.12` **[V]** | Avoid: GPL linkage **[A]**, ORT pin conflict |
| `sherpa-rs` | Archived 2026-06-06 **[V]** | Avoid |
| `tts` 0.26.3 | MIT, last release 2024-07 **[V]** | Needs speech-dispatcher; unsuitable for an appliance |
| **`sherpa-onnx`** (already linked, 2.0.2; latest 2.0.4) | Apache-2.0 **[V]** | `OfflineTts` supports VITS, Matcha, Kokoro, Kitten **[V, `tts.rs`]**. The 2.x library no longer uses espeak-ng **[V, string in shipped DLL]**; Piper/VITS models then need an external phonemizer, while lexicon-based models (Kokoro/Matcha "en_lexicon") need none **[V, crate docs]**. Model licences must be checked per model **[U]** |
| **Pre-rendered WAV phrases** | Depends on the voice | **Phase 1 choice.** Six phrases plus one name per radio, about 2 s each at 48 kHz mono i16, about 200 KB each **[A]** |

Piper voice licences **[V, piper1-gpl `docs/COMMERCIAL_USE.md`]**:

- `en_US-lessac` derives from a research-only corpus (Blizzard 2013) that excludes commercial use, so do not ship it.
- Permissive chains:

  | Licence | Voices |
  |---|---|
  | Public domain | `en_US-ljspeech`, `en_US-norman`, `en_US-kristin`, `en_US-john` |
  | CC0 | `en_US-joe`, `en_US-mike`, `en_US-kathleen` |
  | Apache-2.0 | `en_US-sam` |

- Ship the model card with any voice.

Pi 5 speed and model sizes were not verified **[U]**. They do not matter for pre-rendered phrases.

**Recommendation [A, 80%]:** Phase 1 generates the WAVs in `setup` from a public-domain or CC0 voice, by running Piper as an external program if it is installed. The user can also drop in recorded WAVs. Sigil's binary only plays audio. Phase 2 adds run-time synthesis through the already-linked sherpa-onnx with a lexicon-based model, if dynamic text (radio names added later, numbers) is needed.

## 6. Voice feedback and half-duplex control

The full design is in [bidirectional-radio.md](../design/bidirectional-radio.md). Its key findings:

- **[V]** "Message delivered" is truthful only on `TransportConfirmed`, which is an LXMF delivery proof from the hub's destination.
- **[V]** "Marker created" is **not** truthful today: Sigil receives no execution result from RCH. Until RCH's behaviour is verified in its source and Sigil consumes a result, say "Marker sent".
- **[A]** The reply must wait at least `trailing_id_gap_ms` + 0.5 s after carrier drop, or it collides with the operator's trailing BSS burst.

## 7. Proof of concept

The diagnostic application is specified in [shari-diag.md](../design/shari-diag.md). It is a separate binary, not part of `r3akt-sigil`, so production code is untouched.

## 8. Future deployment

- **Ubuntu x86-64 [A, 80%]:** all proposed crates build there. Runtime needs `libasound2`, a udev rule for `hidraw` (`SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0d8c", GROUP="audio", MODE="0660"`, as in Dire Wolf), and `dialout` group membership for the serial port.
- **Raspberry Pi 5 [A, 70%]:**
  - `scripts/package-linux.sh` already handles aarch64, and sherpa-onnx ships aarch64 libraries.
  - `hidapi` with `linux-native-basic-udev` needs no C toolchain.
  - The Pi 5 USB budget: the SA818 board at 1 W plus an RTL-SDR (Architecture A) plus an optional RNode is likely over the 1.6 A the Pi 5 supplies to USB with a 5 A supply (lower with a 3 A supply). Power the SA818 board separately.
- **Architecture independence:** nothing proposed depends on GPIO, device tree or Pi-specific APIs. A genuine Kits4Hams PiHat on a Pi 5 is a separate option: its UART is the Pi's, so it would need a Pi-specific serial path. Not recommended.

## 9. Recommendation: CONDITIONAL GO

**GO** on the design: Architecture A, the abstraction, and pre-rendered voice feedback. **CONDITIONAL GO** on buying a board, under these conditions:

1. **Do not buy the genuine Kits4Hams SHARI PiHat for PC use.** It needs the Pi header for power and serial **[V]**.
2. **B0BPGS755Q is acceptable to buy for bench validation.** Its listing places power, audio and SA818 programming on USB **[L]**, which was the purchase condition.
   - Two things stay unconfirmed until it arrives: whether serial and audio work at the same time, and the output filter.
   - Budget for an external UHF low-pass filter and a 5.1 V, ≥ 2 A USB-C supply.
   - If audio and HID do not enumerate on a PC in any cable orientation (T-USB-1), return it. Use a board designed for USB from the start instead, such as the **HotSpotRadio-USB** (CM119B + SA818S, bus-powered, filtered, US$106 **[V]**), which runs the same software stack.
3. **Gate 1 (bench, receive only, 1–2 days):** T-USB-*, T-SER-*, T-PTT-1 on a dummy load, T-COS-1. Failure means returning or reworking the board.
4. **Gate 2 (Architecture B decision):** T-RX-3/4 BSS pass criterion (§4). Failure means staying with Architecture A.
5. **Gate 3 (transmit on air):** dummy load first, then deviation and harmonic check. Users report the Aursinc clone has **no low-pass filter** and harmonics only about 45 dB down **[V, forum user reports]**. Add an external UHF low-pass filter before any on-air use, and confirm station identification and automatic-control rules for the licence (Canada: ISED RBR-4) **[U]**.

### Confidence by finding

| # | Finding | Tag | Confidence |
|---|---|---|---|
| F1 | Genuine SHARI PiHat needs the Pi header for power and SA818 serial | V | 90% |
| F2 | B0BPGS755Q is the Aursinc-type board with USB serial and audio | L + A | 80% |
| F3 | PTT is CM1xx GPIO3 via a 5-byte hidraw report | V (PiXX) / H (clone) | 80% |
| F4 | COS is VOLDN, active-low | V (ASL config used with SHARI) / H | 70% |
| F5 | SA818 settings are write-only; the protocol is as tabulated | V | 90% |
| F6 | 1,200-baud AFSK survives SA818 audio | V (APRS with Dire Wolf) | 75% |
| F7 | BSS decodes with Yodel on SA818 audio at ≥95% of SDR | H | 55% |
| F8 | Squelch/COS timing preserves trailing BSS bursts | H | 50% |
| F9 | Native Rust stack (cpal/alsa, hidapi, serialport) with no AllStarLink | V (APIs) / A (integration) | 85% |
| F10 | TTS without GPL in the Sigil binary | V | 85% |
| F11 | Architecture A works with the RTL-SDR co-located (with masking) | A | 70% |
| F12 | Same code runs on x86-64 and Pi 5 | A | 80% |

### Unresolved questions

- U1: The schematic of B0BPGS755Q. The listing identifies the design, but not the USB wiring or the output filter.
- U2: The USB-serial chip, and whether serial and audio can be used at the same time.
- U3: Whether the SA818 or the board has a hardware transmit timeout.
- U4: Yodel's tolerance of de-emphasis twist.
- U5: Whether RCH returns command results over LXMF. Must be checked in RCH source before any "executed" phrase.
- U6: Station identification and automatic-operation rules for Sigil's transmissions.
- U7: Licences of sherpa-onnx lexicon TTS models (Kokoro, Matcha) for redistribution.

## References

- Kits4Hams SHARI PiHat: <https://kits4hams.com/shari-pihat>; setup guide v2.00: <https://kits4hams.com/wp-content/uploads/2024/04/SHARI-PiHat-Allstar-Node-Setup-Procedure-Version-2.00.pdf>; docs repository (Rev K construction manual, not read): <https://github.com/Kits4Hams/docs>
- wb2osz, "SHARI and Dire Wolf": <https://raw.githubusercontent.com/wb2osz/direwolf-doc/main/SHARI-and-Dire-Wolf.pdf>
- Dire Wolf `cm108.c` (GPL-2.0): <https://github.com/wb2osz/direwolf/blob/master/src/cm108.c>
- AllStarLink app_rpt (GPL-2.0): <https://github.com/AllStarLink/app_rpt>. Files read:
  - `include/asterisk/res_usbradio.h`
  - `res/res_usbradio.c` L313–397
  - `channels/chan_simpleusb.c` L673–683, L1347–1385
  - `configs/rpt/simpleusb.conf` L60–108
- AllStarLink docs: <https://allstarlink.github.io/adv-topics/usbinterfaces>, <https://allstarlink.github.io/adv-topics/sa818modules>
- SA818 programming manual and datasheet V3.4 (NiceRF, mirrored): <https://github.com/0x9900/SA818/tree/main/docs>; `sa818.py` (BSD-2-Clause): <https://github.com/0x9900/SA818>
- Aursinc listing: <https://specpicks.com/product/B0BXPBRKQZ>
- AllStarLink forum: [thread 22194](https://community.allstarlink.org/t/will-this-sa818-device-integrate-with-asl3/22194), [thread 24712](https://community.allstarlink.org/t/newbe-allstar-link-aursinc-shari-pi-hat-install/24712)
- HotSpotRadio-USB: <https://hotspotradios.com/hotspotradio-usb>
- Alternatives:
  - AIOC (MIT): <https://github.com/skuep/AIOC>. Needs a Baofeng-style connector on the handheld.
  - Digirig Mobile: <https://digirig.net/product/digirig-mobile/>. US$54.95; PTT on RTS; COS not documented.
- Piper: <https://github.com/rhasspy/piper>, <https://github.com/OHF-Voice/piper1-gpl>; espeak-ng: <https://github.com/espeak-ng/espeak-ng>
- sherpa-onnx: <https://github.com/k2-fsa/sherpa-onnx>
