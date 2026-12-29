# R3AKT Sigil 0.2.0 (alpha)

Sigil 0.2.0 moves to Fabric v0.23.0, the version RCH v3.0.0 uses, understands more radio speech, and warns when a radio is too close to the antenna. It is the first release with a Linux x64 bundle.

This is a pre-release for testing. Read the known limits below before you connect it to a live hub.

## What is new since 0.1.0

- **Fabric v0.23.0.** All Fabric crates moved from a commit of 20 November to the v0.23.0 release, and the position encoding follows RCH v3.0.0. Fabric no longer confirms messages from the hub by itself, so each radio's identity now asks for that and RCH's answers still count as delivered.
- **Overload warning.** Each live transcript records the receiver level, and Sigil logs a warning when a transmission saturates the receiver, which garbles speech. Lower `--gain-db` or move the radio away when you see it.
- **Retries for unclear commands.** With `--preprocess`, Sigil tries a rejected MECP report, or a transmission with no recognized words, again on cleaned audio. It accepts a retry only for a single report with a spoken severity. It is off by default.
- **Offline comparison.** `compare-wav` shows what the original and the cleaned audio of your recordings give, without starting the radio or the publisher.
- **Better Kodiak vocabulary.** MECP revision 12 and contact revision 5 add words that Parakeet misheard in live readings. With them, recordings of a 124-line reading script give 115 correct results for one speaker and 55 for a speaker with a strong accent.
- **Speech model download.** The model's publisher replaced its archive on 25 December, with the encoder's weights in a separate file. The 0.1.0 wizard refuses the new archive; this version installs it. A model installed earlier is still accepted.
- **Linux x64 bundle.** Built on Ubuntu 22.04; it needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12).

**Changed:** the single word "test" no longer sends the MECP code D02, because "theft" was often heard as "test". Say "this is a test".

## Install

| System | File |
|---|---|
| Windows x64 | `r3akt-sigil-0.2.0-windows-x64-parakeet.zip` |
| Linux x64 | `r3akt-sigil-0.2.0-linux-x64-parakeet.tar.gz` |

The SHA-256 of each file is in the `.sha256` file next to it.

1. Extract the archive into a new folder.
2. Give Sigil access to the RTL-SDR dongle:
   - **Windows:** install the [Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/) (x64) if it is not already there, and give the dongle's SDR interface the WinUSB driver ([Nooelec guide](https://support.nooelec.com/hc/en-us/articles/360005298053-NESDR-Installation-Guide)).
   - **Linux:** add the udev rule from the README.
3. In that folder, run `.\r3akt-sigil.exe setup` on Windows or `./r3akt-sigil setup` on Linux, and follow its four steps.

The speech model is not in the bundles. The wizard downloads NVIDIA Parakeet TDT 0.6B v2 (INT8, CC-BY-4.0, 482 MB) and checks each file against a SHA-256 fixed in the executable. Without internet access, copy the model folder to `models/` by hand; the README says where.

**From 0.1.0:** stop the gateway, back up `gateway.toml`, `data/` and `transcripts/`, then copy them and `models/` into the new folder. The settings and the identity registry have not changed format. Moving a gateway that still has undelivered messages from 0.1.0 to 0.2.0 has not been tested.

## Known limits

- **Network stamps:** Sigil sends none. A node on stock Reticulum (Python RNS 1.6.2) enforces them by default and drops Sigil's announces, so do not rely on such a node to carry Sigil's traffic to the hub.
- **BSS radio IDs are not authenticated.** Anyone who transmits a listed ID is published as that radio. Read the limitations section of `docs/kodiak.md` before you enable voice commands on a live hub.
- **Recognition depends on the speaker.** See the reading-script figures above; a command that Kodiak cannot parse completely is ignored.
- **Start-up:** the first delivery can take a few minutes while the Reticulum link to the hub comes up. Messages are queued and retried.
- **Settings:** frequency and gain are command-line options, not settings in `gateway.toml`. The wizard prints the start command with your values.
- **Licence:** the licence of the SDR DSP crates is an open question; see `THIRD_PARTY_NOTICES.md`.

## What was tested

- **On GitHub's Windows and Linux machines:** the automated tests, and each finished bundle: its checksum, `setup` with the real model download, and one computer-spoken command read back.
- **Not tested on this version:** a real radio and RTL-SDR dongle, and delivery to a live RCH v3.0.0 hub. A test on one machine checks delivery and confirmation with a simulated hub.
