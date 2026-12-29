<p align="center">
  <img src="docs/images/sigil-logo.webp" alt="R3AKT Sigil logo: a radio tower inside a glowing ring" width="320">
</p>

# R3AKT Sigil

R3AKT Sigil receives analog narrowband FM on an RTL-SDR. It transcribes speech locally, decodes BSS radio IDs and position reports, and can publish to RCH from a persistent LXMF identity for each authorized radio.

See the [BSS radio compatibility matrix](docs/bss-radio-compatibility.md) for verified and prospective radio models, caveats, and the RF acceptance checklist.

## Set up with the wizard

Run `setup` from the folder that holds the executable. It asks a few questions and does the first installation:

```powershell
.\r3akt-sigil.exe setup
```

1. **Speech model.** It looks for the model and, if you agree, downloads it from its publisher (482 MB for Parakeet). Each file is checked against a SHA-256 fixed in the executable before it is installed. A model that is already there is checked and never replaced.
2. **Receiver.** It asks for the frequency and tuner gain and can open the RTL-SDR with them to confirm the driver works.
3. **Hub and radios.** It asks whether to publish to an RCH hub, for the hub's LXMF delivery hash and Reticulum TCP interfaces, and for the BSS IDs of your radios. Kodiak voice commands stay off unless you turn them on.
4. **Settings.** It writes `gateway.toml` (or the file given with `--config`) and prints the command that starts the gateway. Run on an existing file, it changes only what it asked about.

The wizard never asks for the identity passphrase; it prints how to set it. A computer without internet access needs the model copied to `models/` by hand, or a bundle built with `-ModelPath`. Use `--backend whisper setup` to install the Whisper model instead.

## Run the embedded gateway

To write the settings by hand, copy `gateway.example.toml` to `gateway.toml`. Set `[identity].allowlist` to the radios you operate, `[fabric].tcp_clients` to your Reticulum TCP interfaces, and `[rch].destination_hash` to the hub’s LXMF delivery hash. Set `[rch].enabled = true` after checking the recipient. `[identity].auto_register` permits the first registration of allowlisted radios.

```powershell
$secure = Read-Host 'Identity registry passphrase' -AsSecureString
$env:R3AKT_IDENTITY_PASSPHRASE = [System.Net.NetworkCredential]::new('', $secure).Password
.\target\release\r3akt-sigil.exe listen --config .\gateway.toml --gain-db 0 --save-wav
```

The passphrase must contain at least 16 bytes. Use a strong unique passphrase and retain it separately from backups. On Linux, provide the same environment variable. Identity and Fabric paths are relative to the TOML file. A gateway configured without RCH still writes correlated events locally. `--bss-only` listens for IDs and locations without loading an ASR model.

Configure the radio to send BSS ID or location on PTT release. Wait for the `Listening on` line before transmitting. `gateway_*.json` files identify correlated or unresolved voice and independently decoded positions. The managed LXMF source appears in the Fabric journal under `data/fabric/<rch-delivery-hash>`. A transport proof confirms native Reticulum delivery. Verify application ingestion in RCH chat and on the telemetry map.

### Radios and their identities

Sigil signs each radio's messages with that radio's own Reticulum identity, kept in the encrypted database `radios.sqlite3` under `[identity].registry_path`. Allowlisted radios get a generated identity on first sight. To have RCH show a radio's messages from the operator's own address, import the operator's Reticulum identity file (for example from Sideband or REM):

```powershell
.\target\release\r3akt-sigil.exe radios --config .\gateway.toml list
.\target\release\r3akt-sigil.exe radios --config .\gateway.toml import R4 --identity-file .\r4.identity --replace
```

`list` shows each BSS ID with its LXMF address, identity source, last seen time and last position. Run these commands while the gateway is stopped, with `R3AKT_IDENTITY_PASSPHRASE` set. Replacing an identity changes the radio's LXMF address on RCH. An imported identity used at the same time by the operator's own app announces the same address from two places. A registry kept as separate files by earlier versions is converted automatically on first use; the old files are moved to `legacy-files`.

### Voice commands with Kodiak

Start a transmission with "Kodiak" to send a command instead of chat. For example:

- "Kodiak, urgent, need food" files `MECP/1/S02` with the radio's position.
- "Kodiak, hostile, bearing two seven zero, 800 meters" places a contact marker.
- "Kodiak, list users" sends RCH's `mission.users` command from the radio's identity.

A command that Kodiak cannot parse completely is ignored, never guessed. Sigil publishes four types of message: presence (the radio's position, from its BSS packets), chat, events (MECP reports) and markers (contact reports). Contact reports need a GPS fix from the radio's BSS packets; an event carries the fix as its own location when there is one and is sent without a location otherwise. Set `[rch].send_intents = false` to publish chat only. Read [docs/kodiak.md](docs/kodiak.md) before enabling commands on a live hub, especially its limitations section. An optional laya model classifier exists behind `--features laya`; in testing it added only a few recognitions over the rules ([benchmark](docs/kodiak-laya-benchmark.md)), so the rules stay the default. To try the command language without a radio:

```powershell
cargo run -p kodiak-intent --example kodiak_text -- "Kodiak hostile three thirty two hundred meters"
```

The [gateway architecture](docs/architecture.md) covers event correlation, recovery, telemetry compatibility, and identity backups. The [developer guide](docs/developer-guide.md) describes the modules, signal chain, threading model, file schemas and tests.

## Run on Windows

Run these commands from the project directory. Speech is recognized offline with NVIDIA Parakeet TDT v2 (English, 0.6B parameters, INT8) through Sherpa-ONNX. `setup` downloads the model; to install it by hand, extract it to `models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8`, which contains `encoder.int8.onnx`, `encoder.int8.weights`, `decoder.int8.onnx`, `joiner.int8.onnx` and `tokens.txt`, or pass its directory with `--model`. [Sherpa-ONNX model download](https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2) · [NVIDIA Parakeet TDT v2](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2)

The release executable uses the x64 Visual C++ v14 runtime. [Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/)

```powershell
.\target\release\r3akt-sigil.exe listen --save-wav --monitor-power
```

Leave the channel idle until the console prints its `Listening on` line. Each completed transmission goes to a separate inference worker so the receiver can keep capturing. Ctrl+C closes the receiver and drains queued clips. A continuous open carrier is split into clips up to 30 seconds.

JSON files in `transcripts` contain the source, frequency in Hz, UTC timestamps, audio duration and transcript text. An empty text field indicates the recognizer returned no text. `--save-wav` adds a 16 kHz mono PCM file alongside each JSON. Live start and end timestamps track the received carrier. For WAV imports they record the import time.

### Tune and set gain or squelch

```powershell
.\target\release\r3akt-sigil.exe listen --gain-db 29.7 --squelch-dbfs -42 --monitor-power
```

Gain is rounded to the nearest step the tuner supports. By default the listener measures the idle channel for roughly one second and sets the squelch 8 dB above its median level. For manual squelch, use `--monitor-power` to observe idle and active channel levels, then set `--squelch-dbfs` between them. A more negative threshold opens on weaker signals. See `listen --help` for device index and oscillator correction.

**Overload.** A transmitter close to the receiver (the same room or building) saturates the RTL-SDR, and the saturated audio gives garbled transcripts ("meat food" for "need food"). Each live transcript JSON records the receiver level while the squelch was open, for example `"signal": {"peak_dbfs": 1.6, "adc_clipped_max": 0.31, "overloaded": true}`. `peak_dbfs` is the highest channel power, `adc_clipped_max` the largest share of I/Q samples at the converter's limits in any 20 ms block. A peak of +1.0 dBFS or more marks the transmission as `overloaded` and logs a warning; on air, overloaded transmissions peaked at +1.4 to +1.7 dBFS and clean ones at +0.5 dBFS or less. When it happens, lower `--gain-db` or move the transmitter further away; more gain makes it worse. At 16.6 dB, radios 75–190 m away outdoors peaked between −4 and −22 dBFS.

### Check transcription from WAV

```powershell
.\target\release\r3akt-sigil.exe wav .\voice.wav --save-wav --output-dir .\wav-check
```

WAV mode accepts PCM or float input between 8 and 192 kHz, up to five minutes. It downmixes and resamples the file for transcription. The frequency is a label in WAV mode. Add `--config .\gateway.toml` to use that file's `[kodiak]` settings and wake words, as `listen` does.

### Retry rejected and empty radio commands

Add `--preprocess` to `listen`, `wav` or `gateway-wav` to retry a rejected MECP command, or a transmission with no recognized words, with the same recognizer. The first pass uses the original audio. Sigil leaves accepted commands, chat and cancellations alone. For missing or invalid parameters with an explicit severity, it first shortens a zero-filled tail to 50 ms when present. If needed, it removes a detected opening burst, trims the masked tail, suppresses stationary noise and normalizes peak level. This adds up to two recognition passes on eligible clips.

Parakeet sometimes returns no words for a clear transmission: 13 of 124 lines in a scripted reading on 19 December 2026, with the same audio level as the lines it read. For an empty transcript Sigil always tries both the shortened and the cleaned audio. With no first reading to check against, it accepts a single MECP event with an explicit severity and no extra parameters, and only when the other attempt reads neither a different command nor a cancellation. Replaying that reading, this recovered 6 of the 13 lines, all correctly.

Only a single MECP event with matching explicit severity and no extra parameters can replace a rejection. A conflicting command, cancellation or ambiguity on the shortened clip blocks further retries. The transcript JSON records retry results under `preprocessing` and stores the original rejection under `original_kodiak` when a retry succeeds. The saved WAV stays unchanged. The publisher receives only the selected result.

Compare recordings offline with one model load. The following PowerShell example produces one JSON object per file. It also evaluates cleaning on successful clips to expose regressions. It never starts the radio or publisher.

```powershell
$files = (Get-ChildItem .\transcripts -File -Recurse -Filter *.wav).FullName
.\target\release\r3akt-sigil.exe compare-wav --backend parakeet @files | Set-Content -Encoding utf8 comparison.jsonl
```

Each row includes `before`, `attempts.shortened` (null for a short tail), `attempts.cleaned` and `attempts.selected` (null means keep the original). WAV replay can differ from live recognition because WAV capture rounds floating-point audio to 16-bit samples.

### Use Whisper instead

Whisper (whisper.cpp) remains available. Save a model such as base.en as `models/ggml-base.en.bin`, or pass another with `--model`, and select it with `--backend whisper`. On this project's test CPU Whisper base took about 4 s per clip against about 0.5–0.9 s for Parakeet. [Download base.en](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin)

```powershell
.\target\release\r3akt-sigil.exe listen --backend whisper --save-wav
```

Keep the Sherpa-ONNX and ONNX Runtime DLLs next to the Windows executable; the build places them in the release directory. A Whisper-only build without ONNX Runtime uses `cargo build --release --locked --no-default-features`.

## Build and test

Use the pinned Rust MSVC toolchain, Visual Studio C++ Build Tools with a Windows SDK, CMake on PATH, and an x64 LLVM installation. Point `LIBCLANG_PATH` to the directory containing `libclang.dll` if Cargo cannot discover it. The headless build fetches the pinned SDR-RS DSP dependencies, compiles whisper.cpp, and downloads the Sherpa-ONNX shared libraries for Parakeet.

```powershell
cargo build --release --locked
cargo test --release --locked --workspace
```

Windows USB requires the dongle’s SDR interface to use the WinUSB driver. [Nooelec installation guide](https://support.nooelec.com/hc/en-us/articles/360005298053-NESDR-Installation-Guide)

The radio path uses the CPU-only [SDR-RS DSP crates](https://github.com/jasonherald/rtl-sdr/tree/4380abf4eb7e74953623d063477f89f9b47876d6/crates/sdr-dsp) for decimation, filtering, FM demodulation and channel squelch. The USB driver is [rtl-sdr-rs](https://github.com/ccostes/rtl-sdr-rs) (MPL-2.0), which supports dongles with R820T and R828D tuners. To use [librtlsdr-rs](https://github.com/jasonherald/librtlsdr-rs) instead, which also supports E4000, FC0012, FC0013 and FC2580 tuners, build with `--features librtlsdr`. librtlsdr-rs is GPL-2.0-or-later, so a binary built that way carries that licence; the packaging scripts never enable it. The transcription path uses the same [whisper-rs binding](https://docs.rs/whisper-rs/0.16.0/whisper_rs/) as SDR-RS.

### Package for Windows and Linux

```powershell
.\scripts\package-windows.ps1 -ModelPath .\models\sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8
.\scripts\package-windows.ps1 -WhisperOnly -ModelPath .\models\ggml-base.en.bin
```

The Windows package includes the native executable, runtime DLLs for its selected backend, configuration example, and instructions. From the extracted bundle, run `.\r3akt-sigil.exe` in place of `.\target\release\r3akt-sigil.exe`. Use `-ModelPath` to include a local Parakeet model directory or Whisper model. On Linux x64 or ARM64, install a C/C++ toolchain, CMake, Clang and libclang, then run `sh scripts/package-linux.sh`, optionally with a Parakeet model directory or Whisper model file. The Linux Parakeet bundle carries the Sherpa-ONNX and ONNX Runtime shared libraries and finds them next to the executable. It needs the glibc of the system that built it or a newer one. `WHISPER_ONLY=1` builds a Whisper-only bundle. The embedded mode runs within the executable.

Each script writes `dist/r3akt-sigil-<version>-<os>-<arch>-<backend>`, its `.zip` or `.tar.gz` archive, and a `.sha256` checksum file next to the archive. GitHub builds both x64 bundles with these scripts, installs the speech model in each with `setup` and reads a spoken command back ([workflow](.github/workflows/packages.yml)). A bundled model keeps its own file or directory name. The executable looks for `models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8` or `models/ggml-base.en.bin` by default; pass `--model` for any other name. [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) lists the licences of the native libraries and models.

Linux requires USB access for the account running the gateway. The [librtlsdr-rs](https://github.com/jasonherald/librtlsdr-rs) 0.3.0 README gives this udev rule for dongles with the Realtek USB IDs `0bda:2838` and `0bda:2832`, and a blacklist for the kernel's DVB driver if it binds to the dongle:

```text
# /etc/udev/rules.d/20-rtlsdr.rules
SUBSYSTEM=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2838", MODE="0666"
SUBSYSTEM=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2832", MODE="0666"

# /etc/modprobe.d/blacklist-dvb_usb_rtl28xxu.conf
blacklist dvb_usb_rtl28xxu
```

Reload the rules with `sudo udevadm control --reload-rules && sudo udevadm trigger`, then unplug and replug the dongle. `MODE="0666"` gives every local account access to the dongle, not only the gateway's.

## Live acceptance

With the Nooelec connected, start the listener with `--save-wav`. Check that it reports `Tuned RTL-SDR device 0 to` your channel. Once it reports listening, use two known analog NFM voice transmissions on that channel with enough time for the squelch to close in between. Confirm two detection and completion cycles, two readable console transcripts, and two corresponding JSON and WAV pairs in `transcripts`. A WAV test exercises local inference and file output. The live test also exercises USB tuning, RF capture and demodulation.

## Legacy REST publisher

Use this existing standalone publisher with the legacy voice workflow. Stop the watcher before using embedded publishing on the same event directory. It requires Python 3.11 or later and a running Fabric or YARA HTTP service. Set `api_base_url` in `lxmf.toml` to the live bind address, and set `sender_name` and `destination` for the chat recipient.

To submit a standalone test and then start automatic publishing, run these commands from the project directory.

```powershell
python .\send_lxmf.py --text "R4 transmission test"
python .\send_lxmf.py --watch
```

In a second PowerShell window, run the receiver as usual.

```powershell
.\target\release\r3akt-sigil.exe listen --save-wav
```

The publisher watches `transcripts` for completed live JSON files. If the receiver uses `--output-dir`, give the publisher the same directory with `--watch-dir`. On the first watch of a directory, the publisher skips its existing files. Subsequent runs catch up on new files created while the publisher was stopped. The outbox records each live transcript once and ignores blank transcripts and WAV imports.

A chat message is the spoken text alone. Set `[rch].chat_header = true` to start it with the radio name, the captured frequency and the transmission time (UTC). The publisher sends text through the existing MeshChat-compatible route. [Fabric send handler](https://github.com/FreeTAKTeam/LXMF-rs/blob/de0d7cf767086aa4515390f24f97613db112078d/crates/libs/meshchat-api/src/chat.rs)

### Submission and recovery

`Fabric accepted message` logs the returned LXMF hash. Check the destination chat to verify peer receipt. The receiver continues capturing while the publisher sends or retries.

The SQLite outbox is `.lxmf-outbox.sqlite3` beside the script. Keep it across restarts for deduplication. Connection failures before sending the POST use bounded backoff up to `retry_attempts` total attempts. After Fabric is reachable again, requeue safely deferred submissions with this command.

```powershell
python .\send_lxmf.py --retry-pending
```

The outbox retains HTTP rejections, uncertain responses, and interrupted in-flight attempts for review. An uncertain response can occur after Fabric accepts the message. Check Fabric's conversation history before submitting an uncertain message manually.

### Sender identity shown by the peer

`sender_name` controls the label in the message body. Fabric supplies the actual LXMF source identity. To show `R4` as the peer name, set the active YARA profile's display name to `R4` and announce that identity. For standalone Fabric, set `display_name = "R4"` at the top level of the daemon's active TOML, restart it with the same identity file, and announce. [YARA daemon launcher](https://github.com/FreeTAKTeam/YARA/blob/main/electron/rust-poc-launcher.js)

### Publisher tests

```powershell
python -m unittest -v test_send_lxmf
```

The automated tests exercise the standalone command and automatic publishing against a local HTTP fixture. They cover malformed destinations, Unicode, multiple transcripts, file deduplication across restarts, connection failures, and ambiguous responses. To verify live delivery, send several authorized NFM voice messages after both consoles are ready. Check one accepted hash per transcript, then confirm the messages in the recipient's chat.

## Receive BSS packets

Set the radio's Digital Channel to the intended frequency and select the BSS format. Use the same channel for voice and data. One SDR receives one channel at a time. Use `--frequency-hz` to select the BSS channel, either with voice on that channel or in BSS-only mode.

```powershell
# Capture BSS, including a raw discriminator WAV and failed HDLC candidates.
.\target\release\r3akt-sigil.exe listen --bss-only --gain-db 16.6 --output-dir .\bss-check --bss-diagnostics --bss-capture .\vr-n76-discriminator.wav

# Replay the capture after closing the live receiver with Ctrl+C.
.\target\release\r3akt-sigil.exe bss-wav .\vr-n76-discriminator.wav --output-dir .\bss-replay --bss-diagnostics

# Receive voice and BSS on the same channel with a Parakeet-enabled build.
.\target\release\r3akt-sigil.exe listen --bss --gain-db 16.6
```

`--bss-capture` writes continuous unfiltered mono discriminator audio at 32 kHz. Use a new filename and stop after a short capture for WAV replay. The decoder taps that same audio before speech filtering, de-emphasis and squelch. Combined mode masks recognized BSS intervals before sending the remaining speech to the recognizer. BSS-only mode runs without a speech model.

One `sdr.bss.v1` JSON event is written per verified BSS payload, with a ten-second window for identical repeats. Events carry the frequency, source, sender, audio sample offset and sample rate. The timestamp records the time the receiver or WAV replay decoded the packet. BSS uses Bell 202 (1200 baud, 1200/2200 Hz), NRZI, HDLC flags and bit stuffing, and little-endian CRC-16/X.25. The decoder requires a valid FCS before parsing the BSS marker and fields. `sdr.bss.diagnostic.v1` files preserve recovered bits from rejected candidates with a recognizable BSS marker or repeated HDLC preamble. [HTCommander modem source](https://github.com/Ylianst/HTCommander/blob/dd053f913bbb01c3357e6ebc46beeb750e55e252/src/lib/radio/modem_rx_worker.dart) · [Yodel modem](https://docs.rs/yodel/0.2.0/yodel/)

The location event preserves the raw hex and decodes signed 24-bit latitude and longitude at 30,000 units per degree, following SDRmm. A longer position field can include altitude in metres, speed in km/h, and heading in degrees. Short or out-of-range positions retain the raw bytes with `encoding: unresolved`. The reference location bytes `124F80DDAAF000640000005A` decode to 40° N, 75° W, 100 m, 0 km/h, and 90°. For an independent on-air check, record the radio or app's displayed GPS fix alongside captures at known locations. [SDRmm decoder](https://github.com/Newspicel/sdrmm/blob/fef5a0ecc4a16f08675fb55b15a5301562151914/crates/channels/src/bss/frame.rs) · [SDRmm position fixture](https://github.com/Newspicel/sdrmm/blob/fef5a0ecc4a16f08675fb55b15a5301562151914/crates/channels/src/bss/tests.rs)

A CRC-verified VR-N76 location packet included `0x8B` followed by four bytes before the sender TLV. The event preserves those five bytes as `vr_n76_header_hex`. The meaning of that header remains unresolved.

Replay the same discriminator audio through both workers with `gateway-wav`. Supply each squelch-open interval in milliseconds relative to the start of the recording, because the WAV contains FM discriminator samples without its RF power measurement. Leave at least the correlation timeout in the recording after the last speech interval.

```powershell
.\target\release\r3akt-sigil.exe gateway-wav .\vr-n76-discriminator.wav --rf-open 1000:5000 --rf-open 7000:11500 --output-dir .\gateway-replay
```

Set `forward_bss = true` under `[lxmf]` to forward live BSS messages through the existing watcher. Forwarded chat includes sender and any BSS text. Coordinates and raw location bytes stay in the local event. Start the watcher before receiving the packets you want to forward.

## Licence

R3AKT Sigil and the Kodiak packages under `crates/` are licensed under the Eclipse Public License 2.0; see [LICENSE](LICENSE). [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) lists the licences of the third-party libraries and models.
