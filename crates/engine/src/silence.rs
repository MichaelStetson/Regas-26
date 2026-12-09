//! Background silence scanner for Auto Remove Silence (Jump Cut).
//!
//! Reads an audio clip's active range once into a compact 10 ms RMS dB
//! envelope so the UI can adjust threshold, minimum silence length, and
//! speech padding with instant live preview before splitting/rippling.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bv_core::{Tick, TimeRange};
use bv_timeline::{ClipId, MediaInfo};

use crate::{LockExt, RepaintFn};

/// Resolution of the scanned loudness envelope, in milliseconds per bin.
pub const SILENCE_HOP_MS: u32 = 10;

/// Progress and result of a background clip silence scan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SilenceProgress {
    pub clip: Option<ClipId>,
    pub clip_start: Tick,
    pub clip_duration: Tick,
    /// Seconds of audio read so far, of `total`.
    pub done: f64,
    pub total: f64,
    pub finished: bool,
    pub hop_ms: u32,
    /// RMS level in dBFS for each `hop_ms` bin across the clip's timeline span.
    pub rms_db: Vec<f32>,
    pub error: Option<String>,
}

const BLOCK: usize = 1 << 16;
const CANCELED: &str = "canceled";

pub(crate) struct SilenceJob {
    progress: Arc<Mutex<SilenceProgress>>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

pub(crate) struct SilenceSource {
    pub clip: ClipId,
    pub clip_start: Tick,
    pub clip_duration: Tick,
    pub info: MediaInfo,
    pub stream: u16,
    pub from: Tick,
    pub to: Tick,
    pub rate_scale: f64,
}

impl SilenceJob {
    pub(crate) fn start(source: SilenceSource, repaint: RepaintFn) -> SilenceJob {
        let total = (source.to - source.from).as_seconds_f64().max(1e-3);
        let progress = Arc::new(Mutex::new(SilenceProgress {
            clip: Some(source.clip),
            clip_start: source.clip_start,
            clip_duration: source.clip_duration,
            total,
            hop_ms: SILENCE_HOP_MS,
            ..SilenceProgress::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = {
            let progress = progress.clone();
            let cancel = cancel.clone();
            std::thread::Builder::new()
                .name("bv-silence".into())
                .spawn(move || {
                    let mut last = Instant::now();
                    let mut tick = |seconds: f64| {
                        progress.locked().done += seconds;
                        if last.elapsed() > Duration::from_millis(80) {
                            last = Instant::now();
                            repaint();
                        }
                        !cancel.load(Ordering::Relaxed)
                    };
                    let result = run(&source, &mut tick);
                    let mut p = progress.locked();
                    p.finished = true;
                    p.done = p.total;
                    match result {
                        Ok(bins) => p.rms_db = bins,
                        Err(e) => p.error = Some(e),
                    }
                    drop(p);
                    repaint();
                })
                .expect("could not start the silence scanner thread")
        };
        SilenceJob {
            progress,
            cancel,
            thread: Some(thread),
        }
    }

    pub(crate) fn progress(&self) -> SilenceProgress {
        crate::settled(
            &self.progress,
            self.thread.as_ref(),
            |p| p.finished,
            |p| {
                p.finished = true;
                p.error = Some(crate::STOPPED.into());
            },
        )
    }

    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for SilenceJob {
    fn drop(&mut self) {
        self.cancel();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(source: &SilenceSource, tick: &mut dyn FnMut(f64) -> bool) -> Result<Vec<f32>, String> {
    let mut reader =
        bv_media::open_audio_stream(&source.info, source.stream).map_err(|e| e.to_string())?;
    let rate = f64::from(reader.sample_rate().0.max(1));
    let start_sample = (source.from.as_seconds_f64() * rate).floor().max(0.0) as i64;
    let end_sample = (source.to.as_seconds_f64() * rate)
        .ceil()
        .max(start_sample as f64) as i64;
    let hop_source_secs = (f64::from(SILENCE_HOP_MS) / 1000.0) * source.rate_scale.max(0.05);
    let hop_samples = (hop_source_secs * rate).round().max(1.0) as usize;
    let mut bins = Vec::with_capacity(((end_sample - start_sample) as usize / hop_samples) + 2);
    let mut acc_sq = 0.0f64;
    let mut acc_n = 0usize;
    let mut pos = start_sample;
    while pos < end_sample {
        let n = ((end_sample - pos) as usize).min(BLOCK);
        let buf = reader.read(pos, n).map_err(|e| e.to_string())?;
        let mono = crate::audio_sync::mono(&buf);
        for &s in &mono {
            let v = f64::from(s);
            acc_sq += v * v;
            acc_n += 1;
            if acc_n >= hop_samples {
                let rms = (acc_sq / acc_n as f64).sqrt();
                let db = if rms > 1e-6 {
                    (20.0 * rms.log10()) as f32
                } else {
                    -120.0
                };
                bins.push(db);
                acc_sq = 0.0;
                acc_n = 0;
            }
        }
        pos += n as i64;
        if !tick(n as f64 / rate) {
            return Err(CANCELED.into());
        }
    }
    if acc_n > 0 {
        let rms = (acc_sq / acc_n as f64).sqrt();
        let db = if rms > 1e-6 {
            (20.0 * rms.log10()) as f32
        } else {
            -120.0
        };
        bins.push(db);
    }
    Ok(bins)
}

/// Computes silent timeline ranges to remove from an RMS dB envelope.
///
/// Runs below `threshold_db` lasting at least `min_silence_ms` are padded inward
/// by `padding_ms` on both sides so word attacks and releases stay natural.
pub fn find_silence_ranges(
    rms_db: &[f32],
    hop_ms: u32,
    threshold_db: f32,
    min_silence_ms: u32,
    padding_ms: u32,
    clip_start: Tick,
    clip_duration: Tick,
) -> Vec<TimeRange> {
    if rms_db.is_empty() || hop_ms == 0 || clip_duration <= Tick::ZERO {
        return Vec::new();
    }
    let hop = hop_ms as usize;
    let min_bins = (min_silence_ms as usize).div_ceil(hop).max(1);
    let pad_bins = (padding_ms as usize) / hop;
    let clip_end = clip_start + clip_duration;
    let min_cut = Tick::from_seconds_f64(0.04);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < rms_db.len() {
        if rms_db[i] >= threshold_db {
            i += 1;
            continue;
        }
        let run_start = i;
        while i < rms_db.len() && rms_db[i] < threshold_db {
            i += 1;
        }
        let run_end = i;
        if run_end - run_start < min_bins {
            continue;
        }
        // Leading/trailing silence only pads the side adjacent to speech.
        let cut_start_bin = if run_start == 0 {
            0
        } else {
            run_start.saturating_add(pad_bins)
        };
        let cut_end_bin = if run_end == rms_db.len() {
            run_end
        } else {
            run_end.saturating_sub(pad_bins)
        };
        if cut_end_bin <= cut_start_bin {
            continue;
        }
        let start = clip_start + Tick::from_seconds_f64((cut_start_bin * hop) as f64 / 1000.0);
        let end = (clip_start + Tick::from_seconds_f64((cut_end_bin * hop) as f64 / 1000.0))
            .min(clip_end);
        if end > start && (end - start) >= min_cut {
            out.push(TimeRange::new(start, end - start));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_padded_silence_gaps_and_skips_short_pauses() {
        // 10ms bins: 20 bins speech (-12 dB), 80 bins silence (-60 dB),
        // 20 bins speech, 10 bins short pause (-60 dB), 20 bins speech.
        let mut env = Vec::new();
        env.extend(std::iter::repeat_n(-12.0f32, 20));
        env.extend(std::iter::repeat_n(-60.0f32, 80));
        env.extend(std::iter::repeat_n(-10.0f32, 20));
        env.extend(std::iter::repeat_n(-60.0f32, 10));
        env.extend(std::iter::repeat_n(-14.0f32, 20));
        let start = Tick::from_seconds(2);
        let dur = Tick::from_seconds_f64(1.5);
        let cuts = find_silence_ranges(&env, 10, -35.0, 300, 100, start, dur);
        assert_eq!(cuts.len(), 1);
        // 80 bins = 800ms, minus 100ms padding on each side = 600ms starting at 2.0 + 0.3s.
        assert!((cuts[0].start.as_seconds_f64() - 2.3).abs() < 1e-3);
        assert!((cuts[0].duration.as_seconds_f64() - 0.6).abs() < 1e-3);
    }

    #[test]
    fn trims_leading_silence_without_left_padding() {
        let mut env = vec![-70.0f32; 50];
        env.extend(std::iter::repeat_n(-8.0f32, 30));
        let cuts = find_silence_ranges(
            &env,
            10,
            -35.0,
            300,
            100,
            Tick::ZERO,
            Tick::from_seconds_f64(0.8),
        );
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].start, Tick::ZERO);
        assert!((cuts[0].duration.as_seconds_f64() - 0.4).abs() < 1e-3);
    }
}
