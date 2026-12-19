use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, TimeDelta, Utc};
use clap::Args;
use sdr_dsp::correction::DcBlocker;
use sdr_dsp::demod::FmDemod;
use sdr_dsp::filter::{ComplexFirFilter, DecimatingFirFilter, DeemphasisFilter};
use sdr_dsp::multirate::PowerDecimator;
use sdr_dsp::noise::PowerSquelch;
use sdr_dsp::taps;
use sdr_types::Complex;

use crate::audio::SAMPLE_RATE;
#[cfg(test)]
use crate::capture::OVERLOAD_DBFS;
use crate::capture::{AUDIO_FRAME_LEN, FRAME_MS, Level};
use crate::output::log;

pub use driver::Device;

const USB_RATE: u32 = 1_024_000;
const IF_DOWNSAMPLE: u32 = 32;
pub const IF_RATE: u32 = USB_RATE / IF_DOWNSAMPLE;
const IQ_FRAME_LEN: usize = USB_RATE as usize * FRAME_MS / 1_000;
pub const IF_FRAME_LEN: usize = IQ_FRAME_LEN / IF_DOWNSAMPLE as usize;
const USB_FRAME_BYTES: usize = 2 * IQ_FRAME_LEN;
const AUDIO_DOWNSAMPLE: usize = (IF_RATE / SAMPLE_RATE) as usize;
const CHANNEL_BANDWIDTH_HZ: f64 = 12_500.0;
const SQUELCH_MARGIN_DB: f32 = 8.0;
const RECEIVER_SETTLE_FRAMES: usize = 5;
/// USB transfer size: the driver's default, 128 ms of I/Q at 1.024 MS/s.
const USB_TRANSFER_BYTES: usize = 16 * 32 * 512;
/// Transfers buffered between the USB reader and the DSP: about 4 s.
const USB_QUEUE: usize = 32;

#[derive(Args)]
pub struct Settings {
    /// RTL-SDR device index.
    #[arg(long, default_value_t = 0)]
    pub device_index: u32,
    /// Requested tuner gain in dB, rounded to the nearest supported step.
    #[arg(long, default_value_t = Self::DEFAULT_GAIN_DB, allow_negative_numbers = true)]
    gain_db: f32,
    /// Channel squelch threshold in dBFS. Omit to calibrate at startup.
    #[arg(long, allow_negative_numbers = true)]
    pub squelch_dbfs: Option<f32>,
    /// Tuner frequency correction in parts per million.
    #[arg(long, default_value_t = 0, allow_negative_numbers = true, value_parser = clap::value_parser!(i32).range(-200..=200))]
    ppm: i32,
    /// Print peak channel level and squelch state once per second.
    #[arg(long)]
    pub monitor_power: bool,
}

impl Settings {
    pub const DEFAULT_GAIN_DB: f32 = 29.7;

    /// Settings for device 0 at a manual gain, with everything else at its default.
    pub fn at_gain(gain_db: f32) -> Self {
        Self {
            device_index: 0,
            gain_db,
            squelch_dbfs: None,
            ppm: 0,
            monitor_power: false,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (-10.0..=60.0).contains(&self.gain_db),
            "--gain-db must be between -10 and 60 dB"
        );
        if let Some(dbfs) = self.squelch_dbfs {
            ensure!(
                (-120.0..=0.0).contains(&dbfs),
                "--squelch-dbfs must be between -120 and 0 dBFS"
            );
        }
        Ok(())
    }
}

pub fn open(frequency_hz: u32, settings: &Settings) -> Result<(Device, String)> {
    let mut device = Device::open(settings.device_index)
        .with_context(|| format!("open RTL-SDR device {}", settings.device_index))?;
    device
        .set_sample_rate(USB_RATE)
        .context("set RTL-SDR I/Q sample rate")?;
    if settings.ppm != 0 {
        device
            .set_freq_correction(settings.ppm)
            .context("apply RTL-SDR frequency correction")?;
    }
    device
        .set_center_freq(frequency_hz)
        .with_context(|| format!("tune RTL-SDR to {frequency_hz} Hz"))?;
    // The validated user range fits in the driver's tenths-of-a-dB integer.
    #[expect(clippy::cast_possible_truncation)]
    let requested_gain = (settings.gain_db * 10.0).round() as i32;
    let gain = device
        .set_manual_gain(requested_gain)
        .context("set RTL-SDR tuner gain")?;
    device.reset_buffer().context("reset RTL-SDR USB buffer")?;
    Ok((device, format!("{:.1} dB", f64::from(gain) / 10.0)))
}

pub struct Nfm {
    decimate: PowerDecimator,
    dc_block: DcBlocker,
    channel_filter: ComplexFirFilter,
    squelch: PowerSquelch,
    discriminator: FmDemod,
    iq: Vec<Complex>,
    if_samples: [Complex; IF_FRAME_LEN],
    corrected: [Complex; IF_FRAME_LEN],
    channel: [Complex; IF_FRAME_LEN],
    squelch_buffer: [Complex; IF_FRAME_LEN],
    discriminator_audio: [f32; IF_FRAME_LEN],
    voice: VoiceAudio,
    /// Fraction of the last block's I/Q bytes at the ADC limits.
    adc_clipped: f32,
}

pub struct VoiceAudio {
    deemphasis: DeemphasisFilter,
    audio_filter: DecimatingFirFilter,
    deemphasized: [f32; IF_FRAME_LEN],
    audio: [f32; AUDIO_FRAME_LEN],
}

impl VoiceAudio {
    pub fn new() -> Result<Self> {
        let if_rate = f64::from(IF_RATE);
        Ok(Self {
            deemphasis: DeemphasisFilter::new(750e-6, if_rate)?,
            audio_filter: DecimatingFirFilter::new(
                taps::band_pass(250.0, 3_500.0, 400.0, if_rate, true)?,
                AUDIO_DOWNSAMPLE,
            )?,
            deemphasized: [0.0; IF_FRAME_LEN],
            audio: [0.0; AUDIO_FRAME_LEN],
        })
    }

    pub fn process(
        &mut self,
        discriminator: &[f32; IF_FRAME_LEN],
    ) -> Result<&[f32; AUDIO_FRAME_LEN]> {
        self.deemphasis
            .process(discriminator, &mut self.deemphasized)?;
        let count = self
            .audio_filter
            .process_f32(&self.deemphasized, &mut self.audio)?;
        ensure!(
            count == AUDIO_FRAME_LEN,
            "unexpected NFM audio frame length {count}"
        );
        Ok(&self.audio)
    }
}

impl Nfm {
    pub fn new(threshold: Option<f32>) -> Result<Self> {
        let if_rate = f64::from(IF_RATE);
        Ok(Self {
            decimate: PowerDecimator::new(IF_DOWNSAMPLE)?,
            dc_block: DcBlocker::new(0.002)?,
            channel_filter: ComplexFirFilter::new(taps::low_pass(
                CHANNEL_BANDWIDTH_HZ / 2.0,
                1_500.0,
                if_rate,
                true,
            )?)?,
            squelch: PowerSquelch::new(threshold.unwrap_or_default()),
            // Match SDR-RS's NFM discriminator scaling and retain voice-band audio.
            discriminator: FmDemod::from_hz(CHANNEL_BANDWIDTH_HZ / 2.0, if_rate)?,
            iq: vec![Complex::default(); IQ_FRAME_LEN],
            if_samples: [Complex::default(); IF_FRAME_LEN],
            corrected: [Complex::default(); IF_FRAME_LEN],
            channel: [Complex::default(); IF_FRAME_LEN],
            squelch_buffer: [Complex::default(); IF_FRAME_LEN],
            discriminator_audio: [0.0; IF_FRAME_LEN],
            voice: VoiceAudio::new()?,
            adc_clipped: 0.0,
        })
    }

    /// The last block's receiver level.
    fn level(&self) -> Level {
        Level {
            channel_dbfs: self.squelch.diagnostic_snapshot().last_measured_db,
            adc_clipped: self.adc_clipped,
        }
    }

    fn process(&mut self, bytes: &[u8]) -> Result<()> {
        let clipped = bytes
            .iter()
            .filter(|&&byte| byte == 0 || byte == 255)
            .count();
        // A block holds at most a few hundred thousand bytes: exact in f32.
        #[expect(clippy::cast_precision_loss)]
        let fraction = clipped as f32 / bytes.len().max(1) as f32;
        self.adc_clipped = fraction;
        for (sample, pair) in self.iq.iter_mut().zip(bytes.chunks_exact(2)) {
            *sample = Complex::new(
                (f32::from(pair[0]) - 127.5) / 127.5,
                (f32::from(pair[1]) - 127.5) / 127.5,
            );
        }
        let count = self.decimate.process(&self.iq, &mut self.if_samples)?;
        ensure!(
            count == IF_FRAME_LEN,
            "unexpected NFM IF frame length {count}"
        );
        self.dc_block
            .process(&self.if_samples, &mut self.corrected)?;
        self.channel_filter
            .process(&self.corrected, &mut self.channel)?;
        self.squelch
            .process(&self.channel, &mut self.squelch_buffer)?;
        self.discriminator
            .process(&self.channel, &mut self.discriminator_audio)?;
        self.voice.process(&self.discriminator_audio)?;
        Ok(())
    }
}

pub enum Event<'a> {
    Ready,
    Frame {
        open: bool,
        audio: &'a [f32; AUDIO_FRAME_LEN],
        discriminator_audio: &'a [f32],
        /// When the block's last sample arrived over USB.
        at: DateTime<Utc>,
        /// Receiver level of the block.
        level: Level,
    },
    /// I/Q was dropped before the next frame: this many 20 ms blocks,
    /// rounded up, including a discarded partial block.
    Lost {
        frames: u64,
    },
}

/// One USB transfer, the bytes dropped since the previous delivered
/// transfer, and when the driver delivered it.
struct Transfer {
    buffer: Vec<u8>,
    count: usize,
    lost: u64,
    read_at: DateTime<Utc>,
}

/// Cuts the I/Q byte stream into 20 ms blocks across transfer boundaries.
struct Blocks {
    frame: Vec<u8>,
    filled: usize,
    /// Stream position in bytes, dropped bytes included: blocks start on
    /// an even offset, the I byte of a pair.
    offset: u64,
}

impl Blocks {
    fn new() -> Self {
        Self {
            frame: vec![0; USB_FRAME_BYTES],
            filled: 0,
            offset: 0,
        }
    }

    /// Accounts for `lost` bytes dropped before `input` and returns the
    /// blocks they cost. The partial block straddles the gap, so it is
    /// discarded; after an odd loss the leading Q byte is skipped.
    fn resume(&mut self, input: &mut &[u8], lost: u64) -> u64 {
        if lost == 0 {
            return 0;
        }
        let mut missing = lost + self.filled as u64;
        self.filled = 0;
        self.offset = self.offset.wrapping_add(lost);
        if self.offset % 2 == 1 {
            *input = input.get(1..).unwrap_or_default();
            self.offset = self.offset.wrapping_add(1);
            missing += 1;
        }
        missing.div_ceil(USB_FRAME_BYTES as u64)
    }

    /// Consumes `input` until a block is complete and returns it.
    fn fill(&mut self, input: &mut &[u8]) -> Option<&[u8]> {
        let take = (USB_FRAME_BYTES - self.filled).min(input.len());
        self.frame[self.filled..self.filled + take].copy_from_slice(&input[..take]);
        *input = &input[take..];
        self.filled += take;
        self.offset = self.offset.wrapping_add(take as u64);
        if self.filled < USB_FRAME_BYTES {
            return None;
        }
        self.filled = 0;
        Some(&self.frame)
    }
}

/// How long `bytes` of I/Q take to arrive.
fn usb_duration(bytes: usize) -> TimeDelta {
    TimeDelta::microseconds(
        i64::try_from(bytes as u64 * 1_000_000 / (2 * u64::from(USB_RATE))).unwrap_or(0),
    )
}

/// Receives I/Q until `stopped`, calling `on_event` for every 20 ms block.
///
/// A dedicated thread only reads USB transfers and hands them over, so the
/// dongle is drained continuously. Reading and processing on one thread left
/// a gap after every block in which the dongle's small buffer could overflow;
/// the lost samples shortened AFSK bits and broke BSS frames on a busy
/// computer (21 November 2026).
pub fn receive(
    device: &Device,
    nfm: Nfm,
    calibrate_squelch: bool,
    monitor_power: bool,
    stopped: &AtomicBool,
    on_event: impl FnMut(Event<'_>) -> Result<()>,
) -> Result<()> {
    let reader = device.reader();
    let (filled_tx, filled_rx) = sync_channel::<Transfer>(USB_QUEUE);
    let (spare_tx, spare_rx) = sync_channel::<Vec<u8>>(USB_QUEUE + 2);
    thread::scope(|scope| {
        let usb = scope.spawn(move || read_usb(&reader, &filled_tx, &spare_rx, stopped));
        let result = process(
            nfm,
            calibrate_squelch,
            monitor_power,
            stopped,
            &filled_rx,
            &spare_tx,
            on_event,
        );
        // Unblock and stop the reader whether processing ended or failed.
        stopped.store(true, Ordering::Relaxed);
        drop(filled_rx);
        let usb = usb
            .join()
            .map_err(|_| anyhow::anyhow!("USB reader thread panicked"))?;
        result.and(usb)
    })
}

fn read_usb(
    reader: &driver::Reader<'_>,
    filled: &SyncSender<Transfer>,
    spare: &Receiver<Vec<u8>>,
    stopped: &AtomicBool,
) -> Result<()> {
    let mut lost = 0;
    let mut reuse = None;
    reader
        .stream(USB_TRANSFER_BYTES, |iq| {
            let read_at = Utc::now();
            if stopped.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let mut buffer: Vec<u8> = reuse
                .take()
                .or_else(|| spare.try_recv().ok())
                .unwrap_or_else(|| Vec::with_capacity(USB_TRANSFER_BYTES));
            buffer.clear();
            buffer.extend_from_slice(iq);
            let count = buffer.len();
            match filled.try_send(Transfer {
                buffer,
                count,
                lost,
                read_at,
            }) {
                Ok(()) => lost = 0,
                Err(TrySendError::Full(transfer)) => {
                    // The DSP is over USB_QUEUE transfers behind: keep the
                    // dongle drained and report the gap with the next transfer.
                    lost += count as u64;
                    let lost_ms = count as u64 * 1_000 / (2 * u64::from(USB_RATE));
                    log(format_args!(
                        "Signal processing fell behind; dropped {lost_ms} ms of I/Q"
                    ));
                    reuse = Some(transfer.buffer);
                }
                Err(TrySendError::Disconnected(_)) => return Ok(false),
            }
            Ok(true)
        })
        .context("read I/Q from RTL-SDR")
}

fn process(
    mut nfm: Nfm,
    calibrate_squelch: bool,
    monitor_power: bool,
    stopped: &AtomicBool,
    filled: &Receiver<Transfer>,
    spare: &SyncSender<Vec<u8>>,
    mut on_event: impl FnMut(Event<'_>) -> Result<()>,
) -> Result<()> {
    let mut assembler = Blocks::new();
    let mut blocks = 0_usize;
    let blocks_per_second = 1_000 / FRAME_MS;
    let warmup_blocks = if calibrate_squelch {
        blocks_per_second
    } else {
        RECEIVER_SETTLE_FRAMES
    };
    let mut idle_levels = Vec::with_capacity(warmup_blocks);
    let mut peak = f32::NEG_INFINITY;
    let mut open_in_interval = false;

    while !stopped.load(Ordering::Relaxed) {
        let Transfer {
            buffer,
            count,
            lost,
            read_at,
        } = match filled.recv_timeout(Duration::from_millis(250)) {
            Ok(transfer) => transfer,
            Err(RecvTimeoutError::Timeout) => continue,
            // The reader stopped: it was told to, or its error is joined above.
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut input = &buffer[..count];
        // DSP state is kept across a loss: filters ring out within a block,
        // and the DC estimate and squelch level stay valid. Frames are only
        // numbered once the receiver is ready.
        let missing = assembler.resume(&mut input, lost);
        if missing > 0 && blocks >= warmup_blocks {
            on_event(Event::Lost { frames: missing })?;
        }
        // Transfers need not align with blocks. Preserve I/Q byte pairing.
        while let Some(frame) = assembler.fill(&mut input) {
            nfm.process(frame)?;
            blocks += 1;
            if blocks <= warmup_blocks {
                if calibrate_squelch && blocks > RECEIVER_SETTLE_FRAMES {
                    idle_levels.push(nfm.squelch.diagnostic_snapshot().last_measured_db);
                }
                if blocks == warmup_blocks {
                    if calibrate_squelch {
                        idle_levels.sort_unstable_by(f32::total_cmp);
                        let noise_floor = idle_levels[idle_levels.len() / 2];
                        let threshold = (noise_floor + SQUELCH_MARGIN_DB).clamp(-120.0, 0.0);
                        nfm.squelch.set_level(threshold);
                        log(format_args!(
                            "Idle channel {noise_floor:.1} dBFS, squelch set to {threshold:.1} dBFS"
                        ));
                    }
                    on_event(Event::Ready)?;
                }
                continue;
            }
            let open = nfm.squelch.is_open();
            on_event(Event::Frame {
                open,
                audio: &nfm.voice.audio,
                discriminator_audio: &nfm.discriminator_audio,
                at: read_at - usb_duration(input.len()),
                level: nfm.level(),
            })?;

            if monitor_power {
                let snapshot = nfm.squelch.diagnostic_snapshot();
                peak = peak.max(snapshot.last_measured_db);
                open_in_interval |= open;
                if blocks.is_multiple_of(blocks_per_second) {
                    let state = if open_in_interval { "opened" } else { "closed" };
                    log(format_args!(
                        "Channel peak {peak:.1} dBFS, threshold {:.1} dBFS, squelch {state}",
                        snapshot.level_db
                    ));
                    peak = f32::NEG_INFINITY;
                    open_in_interval = false;
                }
            }
        }
        let _ = spare.try_send(buffer);
    }
    Ok(())
}

/// The RTL-SDR USB driver: `rtl-sdr-rs` (MPL-2.0; R820T and R828D tuners).
#[cfg(not(feature = "librtlsdr"))]
mod driver {
    use anyhow::{Context, Result};
    use rtl_sdr_rs::{CancelHandle, RtlSdr, TunerGain};

    pub struct Device(RtlSdr);

    pub struct Reader<'a>(&'a RtlSdr);

    impl Device {
        pub fn open(index: u32) -> Result<Self> {
            Ok(Self(RtlSdr::open_with_index(usize::try_from(index)?)?))
        }

        pub fn set_sample_rate(&mut self, rate: u32) -> Result<()> {
            Ok(self.0.set_sample_rate(rate)?)
        }

        pub fn set_freq_correction(&mut self, ppm: i32) -> Result<()> {
            Ok(self.0.set_freq_correction(ppm)?)
        }

        pub fn set_center_freq(&mut self, frequency_hz: u32) -> Result<()> {
            Ok(self.0.set_center_freq(frequency_hz)?)
        }

        /// Sets manual gain to the supported step nearest `tenths_db` and
        /// returns it. The driver leaves the RTL2832's own AGC off.
        pub fn set_manual_gain(&mut self, tenths_db: i32) -> Result<i32> {
            let gain = self
                .0
                .get_tuner_gains()?
                .into_iter()
                .min_by_key(|gain| (gain - tenths_db).abs())
                .context("tuner reports no gain steps")?;
            self.0.set_tuner_gain(TunerGain::Manual(gain))?;
            Ok(gain)
        }

        pub fn reset_buffer(&self) -> Result<()> {
            Ok(self.0.reset_buffer()?)
        }

        pub fn reader(&self) -> Reader<'_> {
            Reader(&self.0)
        }
    }

    impl Reader<'_> {
        /// Reads I/Q in transfers of `transfer_bytes` until `on_transfer`
        /// returns `Ok(false)` or fails. Several transfers stay queued, so
        /// the dongle is drained while `on_transfer` runs.
        pub fn stream(
            &self,
            transfer_bytes: usize,
            mut on_transfer: impl FnMut(&[u8]) -> Result<bool>,
        ) -> Result<()> {
            let cancel = CancelHandle::new();
            let mut outcome = Ok(());
            self.0.read_async(0, transfer_bytes, &cancel, |iq| {
                if cancel.is_cancelled() {
                    return;
                }
                match on_transfer(iq) {
                    Ok(true) => {}
                    Ok(false) => cancel.cancel(),
                    Err(error) => {
                        outcome = Err(error);
                        cancel.cancel();
                    }
                }
            })?;
            outcome
        }
    }
}

/// The RTL-SDR USB driver: `librtlsdr-rs` (GPL-2.0-or-later; five tuner
/// families), selected by the `librtlsdr` feature.
#[cfg(feature = "librtlsdr")]
mod driver {
    use std::marker::PhantomData;

    use anyhow::{Context, Result, ensure};
    use librtlsdr_rs::{RtlSdrDevice, RtlSdrReader};

    pub struct Device(RtlSdrDevice);

    pub struct Reader<'a>(RtlSdrReader, PhantomData<&'a ()>);

    impl Device {
        pub fn open(index: u32) -> Result<Self> {
            Ok(Self(RtlSdrDevice::open(index)?))
        }

        pub fn set_sample_rate(&mut self, rate: u32) -> Result<()> {
            Ok(self.0.set_sample_rate(rate)?)
        }

        pub fn set_freq_correction(&mut self, ppm: i32) -> Result<()> {
            Ok(self.0.set_freq_correction(ppm)?)
        }

        pub fn set_center_freq(&mut self, frequency_hz: u32) -> Result<()> {
            Ok(self.0.set_center_freq(frequency_hz)?)
        }

        /// Sets manual gain to the supported step nearest `tenths_db` and
        /// returns it, with the RTL2832's own AGC off.
        pub fn set_manual_gain(&mut self, tenths_db: i32) -> Result<i32> {
            self.0.set_tuner_gain_mode(true)?;
            self.0.set_agc_mode(false)?;
            let gain = self
                .0
                .closest_gain(tenths_db)
                .context("tuner reports no gain steps")?;
            self.0.set_tuner_gain(gain)?;
            Ok(gain)
        }

        pub fn reset_buffer(&self) -> Result<()> {
            Ok(self.0.reset_buffer()?)
        }

        pub fn reader(&self) -> Reader<'_> {
            Reader(self.0.reader(), PhantomData)
        }
    }

    impl Reader<'_> {
        /// Reads I/Q in transfers of `transfer_bytes` until `on_transfer`
        /// returns `Ok(false)` or fails.
        pub fn stream(
            &self,
            transfer_bytes: usize,
            mut on_transfer: impl FnMut(&[u8]) -> Result<bool>,
        ) -> Result<()> {
            let mut buffer = vec![0; transfer_bytes];
            loop {
                let count = self.0.read_sync(&mut buffer)?;
                ensure!(count > 0, "RTL-SDR ended its I/Q stream");
                if !on_transfer(&buffer[..count])? {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    /// Bytes holding their stream position's parity: 0 for I, 1 for Q.
    fn stream(start: u64, len: usize) -> Vec<u8> {
        (start..start + len as u64)
            .map(|offset| u8::from(offset % 2 == 1))
            .collect()
    }

    #[test]
    fn a_usb_loss_discards_the_partial_block_and_keeps_iq_pairing() {
        let block = USB_FRAME_BYTES;
        let mut blocks = Blocks::new();
        let first = stream(0, block + block / 2);
        let mut input = first.as_slice();
        assert_eq!(blocks.resume(&mut input, 0), 0);
        assert!(blocks.fill(&mut input).is_some());
        assert!(
            blocks.fill(&mut input).is_none(),
            "half a block is buffered"
        );
        // Two blocks and one byte are lost, so the next transfer starts on a
        // Q byte: the half block, the loss and the skipped byte cost three.
        let lost = 2 * block as u64 + 1;
        let second = stream((block + block / 2) as u64 + lost, 2 * block + 2);
        let mut input = second.as_slice();
        assert_eq!(blocks.resume(&mut input, lost), 3);
        let mut delivered = 0;
        while let Some(frame) = blocks.fill(&mut input) {
            assert!(frame.chunks_exact(2).all(|pair| pair == [0, 1]));
            delivered += 1;
        }
        assert_eq!(delivered, 2);
        assert_eq!(blocks.filled, 1);
        // An even loss on a block boundary costs exactly its blocks.
        let mut aligned = Blocks::new();
        let third = stream(block as u64, block);
        let mut input = third.as_slice();
        assert_eq!(aligned.resume(&mut input, block as u64), 1);
        assert!(aligned.fill(&mut input).is_some());
    }

    #[derive(Debug, PartialEq)]
    enum Seen {
        Ready,
        Frame(DateTime<Utc>),
        Lost(u64),
    }

    #[test]
    fn losses_after_warmup_are_reported_and_frames_carry_the_read_time() -> Result<()> {
        let block = USB_FRAME_BYTES;
        let (send, filled) = sync_channel(4);
        let (spare, _spares) = sync_channel(4);
        let first_read = Utc::now();
        let second_read = first_read + TimeDelta::milliseconds(200);
        let third_read = second_read + TimeDelta::milliseconds(200);
        let quiet = vec![128; 5 * block];
        let transfer = |count, lost, read_at| Transfer {
            buffer: quiet.clone(),
            count,
            lost,
            read_at,
        };
        // A loss during the five warm-up blocks is not numbered or reported.
        send.send(transfer(2 * block + block / 2, 0, first_read))?;
        send.send(transfer(4 * block + block / 2, block as u64, second_read))?;
        send.send(transfer(2 * block + 2, 2 * block as u64 + 1, third_read))?;
        drop(send);
        let mut seen = Vec::new();
        process(
            Nfm::new(Some(-32.0))?,
            false,
            false,
            &AtomicBool::new(false),
            &filled,
            &spare,
            |event| {
                seen.push(match event {
                    Event::Ready => Seen::Ready,
                    Event::Frame { at, .. } => Seen::Frame(at),
                    Event::Lost { frames } => Seen::Lost(frames),
                });
                Ok(())
            },
        )?;
        assert_eq!(
            seen,
            [
                Seen::Ready,
                // Half a block of the transfer arrived after this block.
                Seen::Frame(second_read - TimeDelta::milliseconds(10)),
                Seen::Lost(3),
                // One block and one byte (0.49 µs) followed it.
                Seen::Frame(third_read - TimeDelta::microseconds(20_000)),
                Seen::Frame(third_read),
            ]
        );
        Ok(())
    }

    #[test]
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn narrowband_chain_recovers_voice_band_tone_and_rejects_off_channel_carrier() -> Result<()> {
        let mut nfm = Nfm::new(Some(-32.0))?;
        let mut frame = vec![0; USB_FRAME_BYTES];
        let mut phase = 0.0;
        for carrier in [800.0, 25_000.0] {
            for _ in 0..5 {
                for (index, pair) in frame.chunks_exact_mut(2).enumerate() {
                    let time = f64::from(u32::try_from(index)?) / f64::from(USB_RATE);
                    phase += (carrier + 1_000.0 * (TAU * 1_000.0 * time).sin()) * TAU
                        / f64::from(USB_RATE);
                    let (q, i) = phase.sin_cos();
                    pair[0] = (127.5 + 55.0 * i).round() as u8;
                    pair[1] = (127.5 + 55.0 * q).round() as u8;
                }
                nfm.process(&frame)?;
            }
            if carrier < 1_000.0 {
                assert!(nfm.squelch.is_open());
                // A 1 kHz tone at 16 kHz has a 16-sample period.
                let (cosine, sine) = nfm.voice.audio.iter().zip(0_u32..).fold(
                    (0.0, 0.0),
                    |(cosine, sine), (&sample, index)| {
                        let (sin, cos) = (TAU * f64::from(index) / 16.0).sin_cos();
                        (
                            cosine + f64::from(sample) * cos,
                            sine + f64::from(sample) * sin,
                        )
                    },
                );
                assert!(cosine.hypot(sine) > 1.0, "voice-band tone is missing");
            } else {
                assert!(!nfm.squelch.is_open(), "off-channel signal opened squelch");
            }
        }
        Ok(())
    }

    /// An on-channel carrier at a normal level stays below the overload
    /// threshold; one driven past the ADC limits reaches it and reports the
    /// clipped bytes.
    #[test]
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn an_overdriven_carrier_reaches_the_overload_threshold() -> Result<()> {
        let level_at = |amplitude: f64| -> Result<Level> {
            let mut nfm = Nfm::new(Some(-32.0))?;
            let mut frame = vec![0; USB_FRAME_BYTES];
            let mut phase = 0.0_f64;
            for _ in 0..5 {
                for pair in frame.chunks_exact_mut(2) {
                    phase += 800.0 * TAU / f64::from(USB_RATE);
                    let (q, i) = phase.sin_cos();
                    pair[0] = (127.5 + amplitude * i).round().clamp(0.0, 255.0) as u8;
                    pair[1] = (127.5 + amplitude * q).round().clamp(0.0, 255.0) as u8;
                }
                nfm.process(&frame)?;
            }
            Ok(nfm.level())
        };
        let normal = level_at(55.0)?;
        assert!(normal.channel_dbfs < OVERLOAD_DBFS - 3.0, "{normal:?}");
        assert!(normal.adc_clipped == 0.0, "{normal:?}");
        let overdriven = level_at(400.0)?;
        assert!(overdriven.channel_dbfs >= OVERLOAD_DBFS, "{overdriven:?}");
        assert!(overdriven.adc_clipped > 0.5, "{overdriven:?}");
        Ok(())
    }
}
