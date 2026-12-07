use crate::model::{RegasProject, TrackKind};
use rodio::{OutputStream, OutputStreamHandle, Sink};
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Decoded stereo 44.1kHz i16 PCM cache for an audio asset (extracted once via FFmpeg).
#[derive(Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved i16 PCM samples
    pub samples: Arc<Vec<i16>>,
    /// Downsampled mono peak envelope (~80 peaks/sec) for crisp VEGAS timeline waveforms
    pub peaks: Arc<Vec<f32>>,
}

pub struct AudioEngine {
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    sink: Option<Sink>,
    pub cache: Arc<Mutex<HashMap<u64, DecodedAudio>>>,
    pub current_peak_l: f32,
    pub current_peak_r: f32,
    last_meter_time: Instant,
}

impl AudioEngine {
    pub fn new() -> Self {
        let (stream, handle) = match OutputStream::try_default() {
            Ok((s, h)) => (Some(s), Some(h)),
            Err(_) => (None, None),
        };
        Self {
            _stream: stream,
            handle,
            sink: None,
            cache: Arc::new(Mutex::new(HashMap::new())),
            current_peak_l: 0.0,
            current_peak_r: 0.0,
            last_meter_time: Instant::now(),
        }
    }

    pub fn stop(&mut self) {
        if let Some(s) = self.sink.take() {
            s.stop();
        }
    }

    /// Mixes up to 120s of timeline audio starting from `playhead_sec` and plays via WASAPI/rodio.
    pub fn play_from(&mut self, project: &RegasProject, playhead_sec: f64) {
        self.stop();
        let Some(ref handle) = self.handle else {
            return;
        };

        let sr = 44100u32;
        let max_len = (project.timeline_duration() - playhead_sec).clamp(0.1, 120.0);
        let total_frames = (max_len * sr as f64) as usize;
        if total_frames == 0 {
            return;
        }

        let cache = self.cache.lock().unwrap();
        let any_solo = project
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Audio && t.solo);
        let master_vol = sanitize_gain(project.master_volume, 1.0);

        let mut mix_l = vec![0.0f32; total_frames];
        let mut mix_r = vec![0.0f32; total_frames];
        let mut any_audio = false;

        // 3ms micro-declick ramp eliminates hard-cut pops at clip boundaries
        const DECLICK_SEC: f64 = 0.003;

        for tr in &project.tracks {
            if tr.kind != TrackKind::Audio || tr.muted || (any_solo && !tr.solo) {
                continue;
            }
            let (pan_l, pan_r) = stereo_pan_gains(tr.pan);
            let tr_gain = sanitize_gain(tr.level, 1.0) * master_vol;
            if tr_gain <= 1e-6 {
                continue;
            }

            for clip in &tr.clips {
                let Some(aid) = clip.asset_id else {
                    continue;
                };
                let Some(audio) = cache.get(&aid) else {
                    continue;
                };
                if audio.sample_rate == 0 {
                    continue;
                }
                let ch = audio.channels.max(1) as usize;
                let src_frames = audio.samples.len() / ch;
                if src_frames == 0 {
                    continue;
                }

                let clip_start = clip.start_sec;
                let clip_end = clip.end_sec();
                if clip_end <= playhead_sec || clip_start >= playhead_sec + max_len {
                    continue;
                }
                any_audio = true;

                let clip_gain = tr_gain * db_to_linear(clip.gain_db);
                if clip_gain <= 1e-6 {
                    continue;
                }
                let speed = clip.speed.clamp(0.05, 8.0);
                let out_start = ((clip_start - playhead_sec).max(0.0) * sr as f64) as usize;
                let out_end = ((clip_end - playhead_sec).min(max_len) * sr as f64) as usize;
                let fade_in = clip.fade_in_sec.max(DECLICK_SEC);
                let fade_out = clip.fade_out_sec.max(DECLICK_SEC);
                let src_sr = audio.sample_rate as f64;
                let inv_out_sr = 1.0 / sr as f64;
                let max_src_idx = src_frames - 1;

                for i in out_start..out_end.min(total_frames) {
                    let tl_t = playhead_sec + i as f64 * inv_out_sr;
                    let local_t = tl_t - clip_start;
                    if local_t < 0.0 || local_t > clip.duration_sec {
                        continue;
                    }
                    let src_t = clip.source_in_sec + local_t * speed;
                    let src_pos = src_t * src_sr;
                    if !src_pos.is_finite() || src_pos < 0.0 {
                        continue;
                    }
                    let sf0 = src_pos.floor() as usize;
                    if sf0 >= src_frames {
                        continue;
                    }
                    let sf1 = (sf0 + 1).min(max_src_idx);
                    let frac = (src_pos - sf0 as f64) as f32;

                    // Linearly interpolated stereo read prevents aliasing/zipper noise on speed changes
                    let idx0 = sf0 * ch;
                    let idx1 = sf1 * ch;
                    let s0_l = audio.samples[idx0] as f32 * (1.0 / 32768.0);
                    let s1_l = audio.samples[idx1] as f32 * (1.0 / 32768.0);
                    let sl = s0_l + (s1_l - s0_l) * frac;

                    let sr_s = if ch > 1 {
                        let s0_r = audio.samples[idx0 + 1] as f32 * (1.0 / 32768.0);
                        let s1_r = audio.samples[idx1 + 1] as f32 * (1.0 / 32768.0);
                        s0_r + (s1_r - s0_r) * frac
                    } else {
                        sl
                    };

                    let mut env = 1.0f32;
                    if local_t < fade_in {
                        env *= (local_t / fade_in).clamp(0.0, 1.0) as f32;
                    }
                    let rem = (clip.duration_sec - local_t).max(0.0);
                    if rem < fade_out {
                        env *= (rem / fade_out).clamp(0.0, 1.0) as f32;
                    }

                    let g = clip_gain * env;
                    mix_l[i] += sl * g * pan_l;
                    mix_r[i] += sr_s * g * pan_r;
                }
            }
        }
        drop(cache);

        if !any_audio {
            return;
        }

        // Tiny 1.5ms master start/end declick ramp so transport start/seek never pops
        let ramp_len = 64usize.min(total_frames / 2);
        for i in 0..ramp_len {
            let w = (i as f32 + 1.0) / ramp_len as f32;
            mix_l[i] *= w;
            mix_r[i] *= w;
            let tail = total_frames - 1 - i;
            mix_l[tail] *= w;
            mix_r[tail] *= w;
        }

        // Pack into an in-memory WAV buffer with transparent soft-clipping limiter
        let wav = encode_stereo_wav(sr, &mix_l, &mix_r);
        if let Ok(sink) = Sink::try_new(handle) {
            if let Ok(decoder) = rodio::Decoder::new(Cursor::new(wav)) {
                sink.append(decoder);
                sink.play();
                self.sink = Some(sink);
            }
        }
    }

    /// Updates the live VEGAS Master Bus stereo VU meter with true stereo peak measurement
    /// and frame-rate-independent fast-attack / silky exponential-release ballistics.
    pub fn sample_meter(&mut self, project: &RegasProject, playhead_sec: f64, is_playing: bool) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_meter_time)
            .as_secs_f32()
            .clamp(0.001, 0.1);
        self.last_meter_time = now;

        let mut target_l = 0.0f32;
        let mut target_r = 0.0f32;

        if is_playing {
            let cache = self.cache.lock().unwrap();
            let any_solo = project
                .tracks
                .iter()
                .any(|t| t.kind == TrackKind::Audio && t.solo);
            let master_vol = sanitize_gain(project.master_volume, 1.0);

            for tr in &project.tracks {
                if tr.kind != TrackKind::Audio || tr.muted || (any_solo && !tr.solo) {
                    continue;
                }
                let (pan_l, pan_r) = stereo_pan_gains(tr.pan);
                let tr_gain = sanitize_gain(tr.level, 1.0) * master_vol;
                if tr_gain <= 1e-6 {
                    continue;
                }

                for clip in &tr.clips {
                    if playhead_sec < clip.start_sec || playhead_sec >= clip.end_sec() {
                        continue;
                    }
                    let Some(aid) = clip.asset_id else {
                        continue;
                    };
                    let Some(audio) = cache.get(&aid) else {
                        continue;
                    };
                    let local_t = (playhead_sec - clip.start_sec).max(0.0);
                    let speed = clip.speed.clamp(0.05, 8.0);
                    let src_t = clip.source_in_sec + local_t * speed;
                    if src_t < 0.0 || !src_t.is_finite() {
                        continue;
                    }

                    // Measure true stereo L/R peak across a ~20ms window around playhead
                    let (pk_l, pk_r) = measure_stereo_window_peak(audio, src_t);

                    let mut env = 1.0f32;
                    if clip.fade_in_sec > 0.005 && local_t < clip.fade_in_sec {
                        env *= (local_t / clip.fade_in_sec).clamp(0.0, 1.0) as f32;
                    }
                    let rem = (clip.duration_sec - local_t).max(0.0);
                    if clip.fade_out_sec > 0.005 && rem < clip.fade_out_sec {
                        env *= (rem / clip.fade_out_sec).clamp(0.0, 1.0) as f32;
                    }

                    let g = tr_gain * db_to_linear(clip.gain_db) * env;
                    target_l += pk_l * g * pan_l;
                    target_r += pk_r * g * pan_r;
                }
            }
        }

        // Match master limiter curve so meter tracks actual output ceiling cleanly
        let target_l = soft_clip(target_l).clamp(0.0, 1.0);
        let target_r = soft_clip(target_r).clamp(0.0, 1.0);

        // VEGAS PPM/VU ballistics: ~18ms brisk attack, ~240ms silky exponential release
        let attack_alpha = 1.0 - (-dt / 0.018).exp();
        let release_alpha = 1.0 - (-dt / 0.240).exp();

        self.current_peak_l =
            advance_meter_ballistic(self.current_peak_l, target_l, attack_alpha, release_alpha);
        self.current_peak_r =
            advance_meter_ballistic(self.current_peak_r, target_r, attack_alpha, release_alpha);
    }
}

#[inline]
fn advance_meter_ballistic(current: f32, target: f32, attack_alpha: f32, release_alpha: f32) -> f32 {
    let alpha = if target >= current {
        attack_alpha
    } else {
        release_alpha
    };
    let next = (current + (target - current) * alpha).clamp(0.0, 1.0);
    if next < 0.001 && target < 0.001 {
        0.0
    } else {
        next
    }
}

/// Samples true stereo L/R peak in a ~20ms window around `src_t` directly from PCM
/// (falling back to the 80Hz peak envelope if raw samples are empty).
fn measure_stereo_window_peak(audio: &DecodedAudio, src_t: f64) -> (f32, f32) {
    let ch = audio.channels.max(1) as usize;
    let total_frames = audio.samples.len() / ch;
    if total_frames > 0 && audio.sample_rate > 0 {
        let center = (src_t * audio.sample_rate as f64) as usize;
        if center < total_frames {
            let half_win = (audio.sample_rate as usize / 100).max(64); // ~10ms each side (20ms window)
            let start = center.saturating_sub(half_win);
            let end = (center + half_win).min(total_frames);
            let span = end.saturating_sub(start).max(1);
            let step = (span / 64).max(1);
            let mut max_l = 0.0f32;
            let mut max_r = 0.0f32;
            let mut f = start;
            while f < end {
                let idx = f * ch;
                let l = (audio.samples[idx] as f32 * (1.0 / 32768.0)).abs();
                let r = if ch > 1 {
                    (audio.samples[idx + 1] as f32 * (1.0 / 32768.0)).abs()
                } else {
                    l
                };
                if l > max_l {
                    max_l = l;
                }
                if r > max_r {
                    max_r = r;
                }
                f += step;
            }
            return (max_l, max_r);
        }
    }

    let pidx = (src_t * 80.0).round() as usize;
    let pk = audio.peaks.get(pidx).copied().unwrap_or(0.0).max(0.0);
    (pk, pk)
}

/// VEGAS-style 0 dB center stereo balance with smooth constant-power cosine attenuation taper.
/// - `pan = 0.0`  -> `(1.0, 1.0)` (unity gain at center)
/// - `pan = -1.0` -> `(1.0, 0.0)` (hard left)
/// - `pan = +1.0` -> `(0.0, 1.0)` (hard right)
/// - `pan = ±0.5` -> smooth -3 dB cosine taper on opposite channel
#[inline]
fn stereo_pan_gains(pan: f32) -> (f32, f32) {
    let p = if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    if p >= 0.0 {
        ((p * FRAC_PI_2).cos().clamp(0.0, 1.0), 1.0)
    } else {
        (1.0, ((-p) * FRAC_PI_2).cos().clamp(0.0, 1.0))
    }
}

#[inline]
fn sanitize_gain(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 4.0)
    } else {
        fallback
    }
}

#[inline]
fn db_to_linear(db: f32) -> f32 {
    if !db.is_finite() || db <= -59.5 {
        return 0.0;
    }
    10.0f32.powf(db.clamp(-60.0, 24.0) / 20.0)
}

/// C1-continuous transparent soft-clipping limiter:
/// - Bit-exact unity pass-through below ±0.85 (-1.4 dBFS)
/// - Smooth hyperbolic tangent knee above ±0.85 compressing peaks cleanly below ±0.995
/// - Never wraps around or produces NaN clicks when multi-track sums exceed 0 dBFS
#[inline]
fn soft_clip(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    const KNEE: f32 = 0.85;
    const HEADROOM: f32 = 0.145;
    let ax = x.abs();
    if ax <= KNEE {
        x
    } else {
        let compressed = KNEE + HEADROOM * ((ax - KNEE) / HEADROOM).tanh();
        x.signum() * compressed
    }
}

fn encode_stereo_wav(sr: u32, l: &[f32], r: &[f32]) -> Vec<u8> {
    let n = l.len().min(r.len());
    let data_bytes = (n * 4) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // Stereo
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..n {
        let sl = (soft_clip(l[i]) * 32767.0)
            .round()
            .clamp(-32767.0, 32767.0) as i16;
        let sr_s = (soft_clip(r[i]) * 32767.0)
            .round()
            .clamp(-32767.0, 32767.0) as i16;
        out.extend_from_slice(&sl.to_le_bytes());
        out.extend_from_slice(&sr_s.to_le_bytes());
    }
    out
}
