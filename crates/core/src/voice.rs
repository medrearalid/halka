//! Native voice engine.
//!
//! capture (cpal, any rate) -> 48 kHz mono -> sonora (AEC3 + NS + AGC2, 10 ms frames)
//!   -> VAD / push-to-talk gate -> Opus 20 ms -> datagram callback
//! datagram -> per-peer Opus decode (+PLC) -> jitter buffer -> stereo mix with seat panning
//!   -> playback (cpal) and the AEC render reference.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Producer, Split};

use crate::api::VoiceQuality;
use crate::id::Id;
use crate::wire::{DG_STREAM_AUDIO, DG_VOICE};

const RATE: u32 = 48_000;
const FRAME10: usize = 480;
const FRAME20: usize = 960;
/// Jitter buffer: start playing once this much is queued, cap queue at MAX to bound latency.
/// Adaptive jitter buffer: start playing after `target` samples are queued. The target starts
/// at one packet (lowest latency), grows on underruns and shrinks again after calm periods.
const TARGET_MIN: usize = FRAME20;
const TARGET_MAX: usize = FRAME20 * 5;
/// Anything queued beyond target + this is stale latency and gets dropped.
const SLACK: usize = FRAME20 * 3;
const CALM_SAMPLES: usize = RATE as usize * 8;
/// RNNoise speech probability needed to open the voice gate.
const VAD_SPEECH: f32 = 0.6;
/// 20 ms frames kept while the gate is shut and sent when it opens.
const PREROLL_FRAMES: usize = 2;
/// Voice-activity hangover so word endings aren't clipped.
const HANGOVER_FRAMES: u32 = 20;

pub type SendFn = Box<dyn Fn(Vec<u8>) + Send + Sync>;

#[derive(Clone, Debug)]
pub struct VoiceOptions {
    pub input: Option<String>,
    pub output: Option<String>,
    pub noise_suppression: bool,
    pub ns_level: u8,
    pub auto_gain_control: bool,
    pub mic_gain_db: f32,
    pub quality: VoiceQuality,
    pub echo_cancellation: bool,
    pub push_to_talk: bool,
    /// KeyboardEvent.code (or "Mouse4"/"Mouse5"); polled globally so PTT works while gaming.
    pub ptt_key: String,
    pub vad_threshold: f32,
}

fn quality_code(q: VoiceQuality) -> u8 {
    match q {
        VoiceQuality::Balanced => 0,
        VoiceQuality::Clear => 1,
        VoiceQuality::Studio => 2,
    }
}

fn quality_from_code(c: u8) -> VoiceQuality {
    match c {
        0 => VoiceQuality::Balanced,
        2 => VoiceQuality::Studio,
        _ => VoiceQuality::Clear,
    }
}

fn quality_bitrate(q: VoiceQuality) -> i32 {
    match q {
        VoiceQuality::Balanced => 48_000,
        VoiceQuality::Clear => 72_000,
        VoiceQuality::Studio => 112_000,
    }
}

struct Peer {
    dec: opus::Decoder,
    queue: VecDeque<f32>,
    last_seq: Option<u16>,
    primed: bool,
    volume: f32,
    pan: f32,
    level: f32,
    target: usize,
    calm: usize,
    last_heard: std::time::Instant,
    last_sample: f32,
    plc_used: u8,
    /// Raw received loudness (dBFS), unclamped: diagnostics and tests.
    db: f32,
}

/// Audio of a screen share we watch: stereo, unpanned, its own jitter buffer.
struct StreamPeer {
    dec: opus::Decoder,
    /// interleaved L,R
    queue: VecDeque<f32>,
    last_seq: Option<u16>,
    primed: bool,
    heard: std::time::Instant,
    /// Adaptive like voice: relayed links jitter more, so the cushion grows on underruns.
    target: usize,
    calm: usize,
}

/// Interleaved stereo samples buffered before stream audio starts playing: 60..200 ms.
const STREAM_TARGET: usize = FRAME20 * 2 * 3;
const STREAM_TARGET_MAX: usize = FRAME20 * 2 * 10;

#[derive(Default)]
struct Mixer {
    peers: HashMap<Id, Peer>,
    streams: HashMap<Id, StreamPeer>,
    volumes: HashMap<Id, f32>,
    pans: HashMap<Id, f32>,
}

struct Shared {
    running: AtomicBool,
    muted: AtomicBool,
    deafened: AtomicBool,
    ptt_down: AtomicBool,
    push_to_talk: AtomicBool,
    ptt_vk: AtomicU32,
    vad_threshold: AtomicU32,
    ns: AtomicBool,
    ns_level: AtomicU8,
    agc: AtomicBool,
    mic_gain_db: AtomicU32,
    quality: AtomicU8,
    adaptive_bps: AtomicU32,
    loopback: AtomicBool,
    input_rate: AtomicU32,
    output_rate: AtomicU32,
    bitrate_bps: AtomicU32,
    aec: AtomicBool,
    self_level: AtomicU32,
    transmitting: AtomicBool,
    mixer: Mutex<Mixer>,
}

/// A running voice session. Dropping it stops audio.
pub struct Voice {
    sh: Arc<Shared>,
    _input: cpal::Stream,
    _output: cpal::Stream,
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.sh.running.store(false, Relaxed);
    }
}

fn find_device(host: &cpal::Host, name: &Option<String>, input: bool) -> Result<cpal::Device> {
    if let Some(n) = name {
        let mut devs = if input {
            host.input_devices()?
        } else {
            host.output_devices()?
        };
        if let Some(d) = devs.find(|d| d.description().map(|x| x.name() == n).unwrap_or(false)) {
            return Ok(d);
        }
        tracing::warn!("audio device {n:?} not found, using default");
    }
    let d = if input {
        host.default_input_device()
    } else {
        host.default_output_device()
    };
    d.context(if input {
        "mikrofon bulunamadı"
    } else {
        "hoparlör bulunamadı"
    })
}

pub fn devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let name = |d: cpal::Device| d.description().ok().map(|x| x.name().to_string());
    let inputs = host
        .input_devices()
        .map(|it| it.filter_map(name).collect())
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|it| it.filter_map(name).collect())
        .unwrap_or_default();
    (inputs, outputs)
}

/// Windows virtual-key code for a KeyboardEvent.code; 0 = unsupported (UI focus-only PTT).
fn virtual_key(code: &str) -> u32 {
    let b = code.as_bytes();
    match code {
        _ if code.len() == 4 && code.starts_with("Key") && b[3].is_ascii_uppercase() => b[3] as u32,
        _ if code.len() == 6 && code.starts_with("Digit") && b[5].is_ascii_digit() => b[5] as u32,
        _ if code.starts_with('F')
            && code[1..]
                .parse::<u32>()
                .is_ok_and(|n| (1..=24).contains(&n)) =>
        {
            0x6F + code[1..].parse::<u32>().unwrap_or(0)
        }
        "Mouse4" => 0x05,
        "Mouse5" => 0x06,
        "Space" => 0x20,
        "Tab" => 0x09,
        "CapsLock" => 0x14,
        "ShiftLeft" => 0xA0,
        "ShiftRight" => 0xA1,
        "ControlLeft" => 0xA2,
        "ControlRight" => 0xA3,
        "AltLeft" => 0xA4,
        "AltRight" => 0xA5,
        "Backquote" => 0xC0,
        _ => 0,
    }
}

#[cfg(windows)]
fn key_down(vk: u32) -> bool {
    // SAFETY: plain Win32 query of one key's state; no hooks, no input interception.
    vk != 0
        && unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) }
            < 0
}

#[cfg(not(windows))]
fn key_down(_: u32) -> bool {
    false // shortcut: global PTT is Windows-only; other OSes rely on focused-window PTT
}

/// 2nd-order Butterworth low-pass biquad used to prevent aliasing when downsampling.
struct BiquadLp {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl BiquadLp {
    fn lowpass(sample_rate: u32, cutoff_hz: f32) -> Self {
        let w0 = std::f32::consts::TAU * (cutoff_hz / sample_rate as f32).clamp(0.01, 0.48);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / std::f32::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w0) * 0.5) / a0,
            b1: (1.0 - cos_w0) / a0,
            b2: ((1.0 - cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Anti-aliased 4-point Catmull-Rom cubic resampler (eliminates linear aliasing & treble loss).
struct Resampler {
    step: f64,
    pos: f64,
    hist: [f32; 4],
    lp: Option<BiquadLp>,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        let lp = (from > to).then(|| BiquadLp::lowpass(from, to as f32 * 0.45));
        Resampler {
            step: from as f64 / to as f64,
            pos: 0.0,
            hist: [0.0; 4],
            lp,
        }
    }
    /// Feed input samples; emits output samples.
    fn push(&mut self, input: &[f32], mut out: impl FnMut(f32)) {
        if self.step == 1.0 {
            input.iter().for_each(|s| out(*s));
            return;
        }
        for &raw in input {
            let s = match &mut self.lp {
                Some(f) => f.process(raw),
                None => raw,
            };
            while self.pos < 1.0 {
                let t = self.pos as f32;
                let [y0, y1, y2, y3] = self.hist;
                let c0 = y1;
                let c1 = 0.5 * (y2 - y0);
                let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
                out(((c3 * t + c2) * t + c1) * t + c0);
                self.pos += self.step;
            }
            self.pos -= 1.0;
            self.hist = [self.hist[1], self.hist[2], self.hist[3], s];
        }
    }
}

fn level_of(frame: &[f32]) -> f32 {
    let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
    let db = 20.0 * rms.max(1e-6).log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// First stage: echo cancellation + high-pass. Noise suppression (RNNoise) and gain control
/// run after it, so the denoiser never sees echo and the AGC never amplifies noise.
fn apm_config(aec: bool) -> sonora::Config {
    sonora::Config {
        echo_canceller: aec.then(Default::default),
        high_pass_filter: Some(Default::default()),
        ..Default::default()
    }
}

fn agc_config() -> sonora::Config {
    sonora::Config {
        // adaptive gain levels quiet mics up to speech loudness; without it AGC2 is only a limiter
        gain_controller2: Some(sonora::config::GainController2 {
            // the default 15 dB start clips normal mics for the first second of every join
            adaptive_digital: Some(sonora::config::AdaptiveDigital {
                initial_gain_db: 6.0,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn apm(config: sonora::Config) -> sonora::AudioProcessing {
    sonora::AudioProcessing::builder()
        .config(config)
        .capture_config(sonora::StreamConfig::new(RATE, 1))
        .render_config(sonora::StreamConfig::new(RATE, 1))
        .build()
}

/// RNNoise (recurrent neural network denoiser) on one 10 ms frame, in place.
/// `wet` in 0..=1 blends denoised and original speech so natural mode keeps vocal warmth.
fn denoise(rnn: &mut nnnoiseless::DenoiseState, frame: &mut [f32; FRAME10], wet: f32) -> f32 {
    let mut scaled = [0f32; FRAME10];
    for (o, i) in scaled.iter_mut().zip(frame.iter()) {
        *o = i * 32768.0; // RNNoise works in 16-bit sample units
    }
    let mut out = [0f32; FRAME10];
    let vad = rnn.process_frame(&mut out, &scaled);
    let dry = 1.0 - wet;
    for (o, i) in frame.iter_mut().zip(out) {
        *o = *o * dry + (i / 32768.0) * wet;
    }
    vad
}

fn configure_opus(enc: &mut opus::Encoder, q: VoiceQuality, adaptive_bps: u32) -> u32 {
    let (app, sig, target_bps, loss_perc, complexity) = match q {
        VoiceQuality::Balanced => (opus::Application::Voip, opus::Signal::Voice, 48_000, 12, 9),
        VoiceQuality::Clear => (opus::Application::Voip, opus::Signal::Voice, 72_000, 8, 10),
        VoiceQuality::Studio => (opus::Application::Audio, opus::Signal::Auto, 112_000, 5, 10),
    };
    let bps = if adaptive_bps > 0 {
        (target_bps as u32).min(adaptive_bps).max(32_000) as i32
    } else {
        target_bps
    };
    let _ = enc.set_application(app);
    let _ = enc.set_signal(sig);
    let _ = enc.set_bitrate(opus::Bitrate::Bits(bps));
    let _ = enc.set_complexity(complexity);
    let _ = enc.set_vbr(true);
    let _ = enc.set_vbr_constraint(false);
    let _ = enc.set_max_bandwidth(opus::Bandwidth::Fullband);
    let _ = enc.set_inband_fec(true);
    let _ = enc.set_packet_loss_perc(loss_perc);
    bps as u32
}

impl Voice {
    pub fn start(opts: &VoiceOptions, send: SendFn) -> Result<Voice> {
        let host = cpal::default_host();
        let idev = find_device(&host, &opts.input, true)?;
        let odev = find_device(&host, &opts.output, false)?;
        let icfg = idev.default_input_config()?;
        let ocfg = odev.default_output_config()?;
        let ns_lvl = if !opts.noise_suppression { 0 } else { opts.ns_level.clamp(1, 2) };
        let init_bps = quality_bitrate(opts.quality) as u32;
        let sh = Arc::new(Shared {
            running: AtomicBool::new(true),
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            ptt_down: AtomicBool::new(false),
            push_to_talk: AtomicBool::new(opts.push_to_talk),
            ptt_vk: AtomicU32::new(virtual_key(&opts.ptt_key)),
            vad_threshold: AtomicU32::new(opts.vad_threshold.to_bits()),
            ns: AtomicBool::new(opts.noise_suppression),
            ns_level: AtomicU8::new(ns_lvl),
            agc: AtomicBool::new(opts.auto_gain_control),
            mic_gain_db: AtomicU32::new(opts.mic_gain_db.clamp(-12.0, 12.0).to_bits()),
            quality: AtomicU8::new(quality_code(opts.quality)),
            adaptive_bps: AtomicU32::new(0),
            loopback: AtomicBool::new(false),
            input_rate: AtomicU32::new(icfg.sample_rate()),
            output_rate: AtomicU32::new(ocfg.sample_rate()),
            bitrate_bps: AtomicU32::new(init_bps),
            aec: AtomicBool::new(opts.echo_cancellation),
            self_level: AtomicU32::new(0),
            transmitting: AtomicBool::new(false),
            mixer: Mutex::new(Mixer::default()),
        });

        let (mut cap_tx, cap_rx) = HeapRb::<f32>::new(RATE as usize).split();
        let (mut ref_tx, ref_rx) = HeapRb::<f32>::new(RATE as usize).split();

        // ---- capture: downmix + resample to 48k, push into the processing ring
        let ich = icfg.channels() as usize;
        let mut rs = Resampler::new(icfg.sample_rate(), RATE);
        let mut mono = Vec::new();
        // test builds only: replace the mic with a 440 Hz tone, clocked by the real capture device
        let tone = cfg!(feature = "test-tone") && opts.input.as_deref() == Some("test-tone");
        let (mut phase, step) = (
            0f32,
            std::f32::consts::TAU * 440.0 / icfg.sample_rate() as f32,
        );
        // test builds only: "wav:<path>" plays a 16-bit mono WAV (at the device rate) as the mic
        #[allow(unused_mut)]
        let mut wav: Option<(Vec<f32>, usize)> = None;
        #[cfg(feature = "test-tone")]
        if let Some(path) = opts.input.as_deref().and_then(|i| i.strip_prefix("wav:")) {
            wav = Some((test_support::load_wav(path, icfg.sample_rate())?, 0));
        }
        let mut on_input = move |data: &[f32]| {
            mono.clear();
            mono.extend(data.chunks(ich).map(|c| c.iter().sum::<f32>() / ich as f32));
            if tone {
                for s in mono.iter_mut() {
                    *s = phase.sin() * 0.3;
                    phase = (phase + step) % std::f32::consts::TAU;
                }
            }
            if let Some((samples, pos)) = wav.as_mut() {
                for s in mono.iter_mut() {
                    *s = samples.get(*pos).copied().unwrap_or(0.0);
                    *pos += 1;
                }
            }
            rs.push(&mono, |s| {
                let _ = cap_tx.try_push(s);
            });
        };
        let err = |e| tracing::warn!("audio stream error: {e}");
        let input = match icfg.sample_format() {
            cpal::SampleFormat::F32 => idev.build_input_stream(
                icfg.config(),
                move |d: &[f32], _: &_| on_input(d),
                err,
                None,
            )?,
            cpal::SampleFormat::I16 => {
                let mut buf = Vec::new();
                idev.build_input_stream(
                    icfg.config(),
                    move |d: &[i16], _: &_| {
                        buf.clear();
                        buf.extend(d.iter().map(|s| *s as f32 / 32768.0));
                        on_input(&buf)
                    },
                    err,
                    None,
                )?
            }
            f => bail!("desteklenmeyen mikrofon formatı: {f:?}"),
        };

        // ---- playback: mix at 48k stereo, resample to device rate
        let och = ocfg.channels() as usize;
        let orate = ocfg.sample_rate();
        let sh_out = sh.clone();
        let mut mixbuf: Vec<f32> = Vec::new();
        let mut monobuf: Vec<f32> = Vec::new();
        let mut left_in: Vec<f32> = Vec::new();
        let mut right_in: Vec<f32> = Vec::new();
        let mut l_out: Vec<f32> = Vec::new();
        let mut r_out: Vec<f32> = Vec::new();
        let mut rs_l = Resampler::new(RATE, orate);
        let mut rs_r = Resampler::new(RATE, orate);
        let mut pending: VecDeque<(f32, f32)> = VecDeque::new();
        let mut on_output = move |out: &mut [f32]| {
            let frames = out.len() / och;
            let need48 = ((frames as f64) * RATE as f64 / orate as f64).ceil() as usize + 2;
            if pending.len() < frames {
                mixbuf.clear();
                mix(&sh_out, need48, &mut mixbuf, &mut monobuf, &mut ref_tx);
                left_in.clear();
                right_in.clear();
                for c in mixbuf.chunks_exact(2) {
                    left_in.push(c[0]);
                    right_in.push(c[1]);
                }
                l_out.clear();
                r_out.clear();
                rs_l.push(&left_in, |s| l_out.push(s));
                rs_r.push(&right_in, |s| r_out.push(s));
                pending.extend(l_out.iter().copied().zip(r_out.iter().copied()));
            }
            for f in out.chunks_mut(och) {
                let (l, r) = pending.pop_front().unwrap_or((0.0, 0.0));
                match f.len() {
                    1 => f[0] = (l + r) * 0.5,
                    _ => {
                        f[0] = l;
                        f[1] = r;
                        f[2..].fill(0.0);
                    }
                }
            }
            pending.truncate(frames * 4);
        };
        let output = match ocfg.sample_format() {
            cpal::SampleFormat::F32 => odev.build_output_stream(
                ocfg.config(),
                move |d: &mut [f32], _: &_| on_output(d),
                err,
                None,
            )?,
            cpal::SampleFormat::I16 => {
                let mut buf = Vec::new();
                odev.build_output_stream(
                    ocfg.config(),
                    move |d: &mut [i16], _: &_| {
                        buf.resize(d.len(), 0.0);
                        on_output(&mut buf);
                        for (o, s) in d.iter_mut().zip(&buf) {
                            *o = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                        }
                    },
                    err,
                    None,
                )?
            }
            f => bail!("desteklenmeyen hoparlör formatı: {f:?}"),
        };

        // ---- processing thread: APM + gate + encode
        let sh_p = sh.clone();
        std::thread::Builder::new()
            .name("halka-voice".into())
            .spawn(move || process(sh_p, cap_rx, ref_rx, send))?;

        input.play()?;
        output.play()?;
        Ok(Voice {
            sh,
            _input: input,
            _output: output,
        })
    }

    pub fn set_muted(&self, v: bool) {
        self.sh.muted.store(v, Relaxed)
    }
    pub fn set_deafened(&self, v: bool) {
        self.sh.deafened.store(v, Relaxed)
    }
    pub fn set_ptt(&self, down: bool) {
        self.sh.ptt_down.store(down, Relaxed)
    }
    pub fn set_loopback(&self, on: bool) {
        self.sh.loopback.store(on, Relaxed);
        let mut m = self.sh.mixer.lock();
        if on {
            m.pans.insert(Id::ZERO, 0.0);
        } else {
            m.pans.remove(&Id::ZERO);
            m.peers.remove(&Id::ZERO);
        }
    }
    pub fn set_adaptive_bps(&self, bps: u32) {
        self.sh.adaptive_bps.store(bps, Relaxed);
    }
    pub fn stats(&self) -> crate::api::AudioStats {
        let m = self.sh.mixer.lock();
        let avg_target = if m.peers.is_empty() {
            TARGET_MIN
        } else {
            m.peers.values().map(|p| p.target).sum::<usize>() / m.peers.len()
        };
        crate::api::AudioStats {
            quality: quality_from_code(self.sh.quality.load(Relaxed)),
            bitrate_bps: self.sh.bitrate_bps.load(Relaxed),
            ns_level: self.sh.ns_level.load(Relaxed),
            agc: self.sh.agc.load(Relaxed),
            mic_gain_db: f32::from_bits(self.sh.mic_gain_db.load(Relaxed)),
            input_rate: self.sh.input_rate.load(Relaxed),
            output_rate: self.sh.output_rate.load(Relaxed),
            jitter_ms: ((avg_target * 1000) / RATE as usize) as u32,
        }
    }
    pub fn apply(&self, o: &VoiceOptions) {
        let ns_lvl = if !o.noise_suppression { 0 } else { o.ns_level.clamp(1, 2) };
        self.sh.push_to_talk.store(o.push_to_talk, Relaxed);
        self.sh.ptt_vk.store(virtual_key(&o.ptt_key), Relaxed);
        self.sh
            .vad_threshold
            .store(o.vad_threshold.to_bits(), Relaxed);
        self.sh.ns.store(o.noise_suppression, Relaxed);
        self.sh.ns_level.store(ns_lvl, Relaxed);
        self.sh.agc.store(o.auto_gain_control, Relaxed);
        self.sh
            .mic_gain_db
            .store(o.mic_gain_db.clamp(-12.0, 12.0).to_bits(), Relaxed);
        self.sh.quality.store(quality_code(o.quality), Relaxed);
        self.sh.aec.store(o.echo_cancellation, Relaxed);
    }
    pub fn set_volume(&self, peer: Id, v: f32) {
        let mut m = self.sh.mixer.lock();
        m.volumes.insert(peer, v.clamp(0.0, 2.0));
        if let Some(p) = m.peers.get_mut(&peer) {
            p.volume = v.clamp(0.0, 2.0);
        }
    }
    /// -1 (left) .. 1 (right) for each peer; peers not listed are dropped from the mix.
    pub fn set_layout(&self, pans: HashMap<Id, f32>) {
        let mut m = self.sh.mixer.lock();
        m.peers.retain(|id, _| pans.contains_key(id));
        for (id, p) in m.peers.iter_mut() {
            p.pan = pans[id];
        }
        m.pans = pans;
    }

    /// Levels (0..1) of self and every peer, for the UI.
    pub fn levels(&self, me: Id) -> Vec<(Id, f32)> {
        let m = self.sh.mixer.lock();
        let mut v: Vec<(Id, f32)> = m
            .peers
            .iter()
            .filter(|(id, _)| **id != Id::ZERO)
            .map(|(id, p)| (*id, p.level))
            .collect();
        let raw = f32::from_bits(self.sh.self_level.load(Relaxed));
        // the mic test (deafened/loopback, no remote peers) shows the raw level so the threshold can be tuned
        let test = (self.sh.deafened.load(Relaxed) || self.sh.loopback.load(Relaxed))
            && m.peers.keys().all(|id| *id == Id::ZERO);
        let tx = self.sh.transmitting.load(Relaxed);
        v.push((me, if tx || test { raw } else { 0.0 }));
        v
    }

    /// Unclamped dBFS of what we last mixed from `peer` (diagnostics).
    pub fn peer_db(&self, peer: Id) -> Option<f32> {
        self.sh.mixer.lock().peers.get(&peer).map(|p| p.db)
    }

    /// Incoming voice datagram from `peer` (already authorized by the node).
    pub fn receive(&self, peer: Id, dg: &[u8]) {
        receive_into(&self.sh, peer, dg)
    }

    /// Incoming screen-share audio from `peer`, whose stream we watch (checked by the node).
    pub fn receive_stream(&self, peer: Id, dg: &[u8]) {
        receive_stream_into(&self.sh, peer, dg)
    }

    /// Interleaved samples of `peer`'s stream audio waiting to play (tests).
    pub fn stream_buffered(&self, peer: Id) -> usize {
        self.sh.mixer.lock().streams.get(&peer).map_or(0, |s| s.queue.len())
    }
}

fn receive_stream_into(sh: &Shared, peer: Id, dg: &[u8]) {
    {
        if dg.len() < 4 || dg[0] != DG_STREAM_AUDIO {
            return;
        }
        let seq = u16::from_le_bytes([dg[1], dg[2]]);
        let mut m = sh.mixer.lock();
        let p = match m.streams.entry(peer) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let Ok(dec) = opus::Decoder::new(RATE, opus::Channels::Stereo) else {
                    return;
                };
                v.insert(StreamPeer {
                    dec,
                    queue: VecDeque::new(),
                    last_seq: None,
                    primed: false,
                    heard: std::time::Instant::now(),
                    target: STREAM_TARGET,
                    calm: 0,
                })
            }
        };
        let mut pcm = [0f32; FRAME20 * 2 * 3];
        // After >=2s of silence, treat as a fresh talk-spurt so u16 seq wraparound never drops audio.
        if p.heard.elapsed() >= Duration::from_secs(2) {
            p.last_seq = None;
            p.primed = false;
            p.target = STREAM_TARGET;
            p.calm = 0;
            p.queue.clear();
        }
        if let Some(last) = p.last_seq {
            let gap = seq.wrapping_sub(last) as i16;
            if gap <= 0 {
                return;
            }
            for _ in 1..gap.min(4) {
                // conceal short losses
                if let Ok(n) = p.dec.decode_float(&[], &mut pcm[..FRAME20 * 2], false) {
                    p.queue.extend(&pcm[..n * 2]);
                }
            }
        }
        p.last_seq = Some(seq);
        p.heard = std::time::Instant::now();
        if let Ok(n) = p.dec.decode_float(&dg[3..], &mut pcm, false) {
            p.queue.extend(&pcm[..n * 2]);
        }
        if p.queue.len() > p.target + SLACK * 2 {
            let drop = p.queue.len() - p.target;
            p.queue.drain(..drop & !1);
        }
    }
}

/// Stereo Opus for screen-share audio: 20 ms of 48 kHz interleaved stereo in, datagram out.
pub struct StreamAudioEncoder {
    enc: opus::Encoder,
    seq: u16,
    buf: Vec<u8>,
}

impl StreamAudioEncoder {
    pub fn new() -> Result<Self> {
        let mut enc = opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio)?;
        enc.set_bitrate(opus::Bitrate::Bits(128_000))?;
        let _ = enc.set_complexity(10);
        let _ = enc.set_vbr(true);
        let _ = enc.set_vbr_constraint(false);
        let _ = enc.set_max_bandwidth(opus::Bandwidth::Fullband);
        let _ = enc.set_inband_fec(true);
        let _ = enc.set_packet_loss_perc(10);
        // stays under QUIC's ~1200-byte datagram limit; a bigger frame fails to encode and is skipped
        Ok(Self { enc, seq: 0, buf: vec![0; 1160] })
    }

    pub fn encode(&mut self, pcm: &[f32]) -> Option<Vec<u8>> {
        debug_assert_eq!(pcm.len(), FRAME20 * 2);
        let n = self.enc.encode_float(pcm, &mut self.buf[3..]).ok()?;
        self.buf[0] = DG_STREAM_AUDIO;
        self.buf[1..3].copy_from_slice(&self.seq.to_le_bytes());
        self.seq = self.seq.wrapping_add(1);
        Some(self.buf[..3 + n].to_vec())
    }
}

fn receive_into(sh: &Shared, peer: Id, dg: &[u8]) {
    {
        if dg.len() < 4 || dg[0] != DG_VOICE {
            return;
        }
        let seq = u16::from_le_bytes([dg[1], dg[2]]);
        let pkt = &dg[3..];
        let mut m = sh.mixer.lock();
        let Some(&pan) = m.pans.get(&peer) else {
            return;
        };
        let volume = m.volumes.get(&peer).copied().unwrap_or(1.0);
        let p = match m.peers.entry(peer) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let Ok(dec) = opus::Decoder::new(RATE, opus::Channels::Mono) else {
                    return;
                };
                v.insert(Peer {
                    dec,
                    queue: VecDeque::new(),
                    last_seq: None,
                    primed: false,
                    volume,
                    pan,
                    level: 0.0,
                    target: TARGET_MIN,
                    calm: 0,
                    last_heard: std::time::Instant::now(),
                    last_sample: 0.0,
                    plc_used: 0,
                    db: -200.0,
                })
            }
        };
        let mut pcm = [0f32; FRAME20 * 3];
        // After >=2s of silence/AFK, treat as a fresh talk-spurt so u16 seq wraparound never drops audio.
        if p.last_heard.elapsed() >= Duration::from_secs(2) {
            p.last_seq = None;
            p.primed = false;
            p.target = TARGET_MIN;
            p.calm = 0;
            p.queue.clear();
        }
        if let Some(last) = p.last_seq {
            let gap = seq.wrapping_sub(last) as i16;
            if gap <= 0 {
                return; // duplicate or late
            }
            // conceal short losses; longer gaps are a talk-spurt restart
            if (2..=4).contains(&gap) {
                for i in 0..(gap - 1) {
                    let fec = i == gap - 2;
                    let input: &[u8] = if fec { pkt } else { &[] };
                    if let Ok(n) = p.dec.decode_float(input, &mut pcm[..FRAME20], fec) {
                        p.queue.extend(&pcm[..n]);
                    }
                }
            }
        }
        p.last_seq = Some(seq);
        p.last_heard = std::time::Instant::now();
        if let Ok(n) = p.dec.decode_float(pkt, &mut pcm, false) {
            p.queue.extend(&pcm[..n]);
            #[cfg(feature = "test-tone")]
            test_support::RECORDING.lock().extend_from_slice(&pcm[..n]);
        }
        if p.queue.len() > p.target + SLACK {
            let drop = p.queue.len() - p.target;
            p.queue.drain(..drop);
        }
    }
}

/// Pull `frames` 48 kHz stereo frames from all peers into `out` (interleaved L,R).
fn mix(
    sh: &Shared,
    frames: usize,
    out: &mut Vec<f32>,
    mono: &mut Vec<f32>,
    reference: &mut impl Producer<Item = f32>,
) {
    out.resize(frames * 2, 0.0);
    out.fill(0.0);
    let deaf = sh.deafened.load(Relaxed);
    mono.resize(frames, 0.0);
    mono.fill(0.0);
    {
        let mut m = sh.mixer.lock();
        for p in m.peers.values_mut() {
            if !p.primed {
                p.primed = p.queue.len() >= p.target;
                if !p.primed {
                    p.level *= 0.8;
                    continue;
                }
            }
            let theta = (p.pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            let (gl, gr) = (theta.cos() * p.volume, theta.sin() * p.volume);
            let mut energy = 0.0;
            for i in 0..frames {
                let s = match p.queue.pop_front() {
                    Some(s) => {
                        p.plc_used = 0;
                        p.last_sample = s;
                        s
                    }
                    None => {
                        // Bridge brief single-packet jitter with Opus PLC before unpriming,
                        // and ramp smoothly toward zero to eliminate audible underrun clicks.
                        if p.plc_used < 1 {
                            let mut plc = [0f32; FRAME20];
                            if let Ok(n) = p.dec.decode_float(&[], &mut plc, false) && n > 0 {
                                p.plc_used += 1;
                                p.queue.extend(&plc[..n]);
                                if let Some(s) = p.queue.pop_front() {
                                    p.last_sample = s;
                                    energy += s * s;
                                    out[i * 2] += s * gl;
                                    out[i * 2 + 1] += s * gr;
                                    mono[i] += s * p.volume;
                                    continue;
                                }
                            }
                        }
                        p.primed = false;
                        p.target = (p.target + FRAME20).min(TARGET_MAX);
                        p.calm = 0;
                        for j in i..frames {
                            p.last_sample *= 0.90;
                            out[j * 2] += p.last_sample * gl;
                            out[j * 2 + 1] += p.last_sample * gr;
                        }
                        break;
                    }
                };
                energy += s * s;
                out[i * 2] += s * gl;
                out[i * 2 + 1] += s * gr;
                mono[i] += s * p.volume;
            }
            p.calm += frames;
            if p.calm > CALM_SAMPLES {
                p.calm = 0;
                p.target = p.target.saturating_sub(FRAME10).max(TARGET_MIN);
            }
            let rms = (energy / frames as f32).sqrt();
            p.db = 20.0 * rms.max(1e-10).log10();
            let lvl = level_of(&[rms]);
            p.level = if lvl > p.level {
                lvl
            } else {
                p.level * 0.85 + lvl * 0.15
            };
        }
        // a stream we stopped watching (or that ended) goes quiet; forget it
        m.streams.retain(|_, s| s.heard.elapsed() < Duration::from_secs(2));
        for s in m.streams.values_mut() {
            if !s.primed {
                s.primed = s.queue.len() >= s.target;
                if !s.primed {
                    continue;
                }
            }
            for i in 0..frames {
                let (Some(l), Some(r)) = (s.queue.pop_front(), s.queue.pop_front()) else {
                    // underrun: rebuffer with more cushion
                    s.primed = false;
                    s.target = (s.target + FRAME20 * 2).min(STREAM_TARGET_MAX);
                    s.calm = 0;
                    break;
                };
                out[i * 2] += l;
                out[i * 2 + 1] += r;
                mono[i] += (l + r) * 0.5;
            }
            s.calm += frames;
            if s.calm > CALM_SAMPLES {
                s.calm = 0;
                s.target = s.target.saturating_sub(FRAME10 * 2).max(STREAM_TARGET);
            }
        }
    }
    for s in out.iter_mut() {
        // soft knee limiter: transparent below 0.8, never exceeds 1.0
        let a = s.abs();
        if a > 0.8 {
            *s = s.signum() * (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh());
        }
    }
    if deaf {
        out.fill(0.0);
        mono.fill(0.0);
    }
    for s in mono.iter().copied() {
        let _ = reference.try_push(s);
    }
}

fn process(
    sh: Arc<Shared>,
    mut cap: impl Consumer<Item = f32>,
    mut reference: impl Consumer<Item = f32>,
    send: SendFn,
) {
    let (mut ns_lvl, mut aec) = (sh.ns_level.load(Relaxed), sh.aec.load(Relaxed));
    let (mut cur_q, mut cur_abps) = (sh.quality.load(Relaxed), sh.adaptive_bps.load(Relaxed));
    let mut front = apm(apm_config(aec));
    let mut agc = apm(agc_config());
    let mut rnn = nnnoiseless::DenoiseState::new();
    let mut vad_max = 0f32;
    let mut raw_energy = 0f32;
    let mut preroll: VecDeque<Vec<u8>> = VecDeque::new();
    let mut enc = match opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip) {
        Ok(e) => e,
        Err(e) => return tracing::error!("opus: {e}"),
    };
    let active_bps = configure_opus(&mut enc, quality_from_code(cur_q), cur_abps);
    sh.bitrate_bps.store(active_bps, Relaxed);
    let (mut inp, mut rf, mut outp) = ([0f32; FRAME10], [0f32; FRAME10], [0f32; FRAME10]);
    let mut frame20 = Vec::with_capacity(FRAME20);
    let mut seq: u16 = 0;
    let mut hang = 0u32;
    let mut pkt = vec![0u8; 1200];
    while sh.running.load(Relaxed) {
        if cap.occupied_len() < FRAME10 {
            std::thread::sleep(Duration::from_millis(3));
            continue;
        }
        // stay realtime: if capture backed up (thread starved), skip ahead
        while cap.occupied_len() > FRAME10 * 8 {
            cap.skip(FRAME10);
        }
        let (nl2, a2) = (sh.ns_level.load(Relaxed), sh.aec.load(Relaxed));
        if (nl2, a2) != (ns_lvl, aec) {
            (ns_lvl, aec) = (nl2, a2);
            front.apply_config(apm_config(aec));
        }
        let (q2, ab2) = (sh.quality.load(Relaxed), sh.adaptive_bps.load(Relaxed));
        if (q2, ab2) != (cur_q, cur_abps) {
            (cur_q, cur_abps) = (q2, ab2);
            let bps = configure_opus(&mut enc, quality_from_code(cur_q), cur_abps);
            sh.bitrate_bps.store(bps, Relaxed);
        }
        cap.pop_slice(&mut inp);
        let got = reference.pop_slice(&mut rf);
        rf[got..].fill(0.0);
        while reference.occupied_len() > FRAME10 * 20 {
            reference.skip(FRAME10);
        }
        let _ = front.process_render_f32(&[&rf], &mut [&mut [0f32; FRAME10][..]]);
        if front
            .process_capture_f32(&[&inp], &mut [&mut outp])
            .is_err()
        {
            outp = inp;
        }
        let vad = match ns_lvl {
            1 => denoise(&mut rnn, &mut outp, 0.72),
            2 => denoise(&mut rnn, &mut outp, 1.0),
            _ => 1.0,
        };
        vad_max = vad_max.max(vad);
        let gain_db = f32::from_bits(sh.mic_gain_db.load(Relaxed));
        if gain_db.abs() > 0.05 {
            let g = 10f32.powf(gain_db / 20.0);
            for s in outp.iter_mut() {
                *s = (*s * g).clamp(-1.0, 1.0);
            }
        }
        // gate threshold and meter use the level before AGC, so saved thresholds keep their meaning
        raw_energy += outp.iter().map(|s| s * s).sum::<f32>();
        if sh.agc.load(Relaxed) {
            let mut gained = [0f32; FRAME10];
            if agc
                .process_capture_f32(&[&outp], &mut [&mut gained])
                .is_ok()
            {
                outp = gained;
            }
        }
        frame20.extend_from_slice(&outp);
        if frame20.len() < FRAME20 {
            continue;
        }
        let level = level_of(&[(raw_energy / FRAME20 as f32).sqrt()]);
        raw_energy = 0.0;
        sh.self_level.store(level.to_bits(), Relaxed);
        let loopback = sh.loopback.load(Relaxed);
        let open = if sh.muted.load(Relaxed) || (sh.deafened.load(Relaxed) && !loopback) {
            false
        } else if loopback {
            true
        } else if sh.push_to_talk.load(Relaxed) {
            sh.ptt_down.load(Relaxed) || key_down(sh.ptt_vk.load(Relaxed))
        } else {
            // with the denoiser on, the gate opens on actual speech, not on any loud sound
            // (keyboard, mouse clicks, fans); the threshold stays a floor on loudness
            let loud = level >= f32::from_bits(sh.vad_threshold.load(Relaxed));
            let vad_floor = if ns_lvl == 1 { 0.45 } else { VAD_SPEECH };
            if loud && (ns_lvl == 0 || vad_max >= vad_floor) {
                hang = HANGOVER_FRAMES;
            }
            hang = hang.saturating_sub(1);
            hang > 0
        };
        sh.transmitting.store(open, Relaxed);
        // Always encode, so the frames just before the gate opens exist: they are sent first
        // (pre-roll) and the first syllable after a pause isn't clipped.
        let encoded = enc.encode_float(&frame20, &mut pkt[3..]).ok().map(|n| {
            pkt[0] = DG_VOICE;
            pkt[1..3].copy_from_slice(&seq.to_le_bytes());
            pkt[..3 + n].to_vec()
        });
        // seq advances while silent too, so receivers see a talk-spurt restart, not loss
        seq = seq.wrapping_add(1);
        if let Some(p) = encoded {
            if loopback {
                receive_into(&sh, Id::ZERO, &p);
            } else if open {
                preroll.drain(..).for_each(&send);
                send(p);
            } else if !sh.muted.load(Relaxed) && !sh.deafened.load(Relaxed) {
                preroll.push_back(p);
                if preroll.len() > PREROLL_FRAMES {
                    preroll.pop_front();
                }
            } else {
                preroll.clear();
            }
        }
        frame20.clear();
        vad_max = 0.0;
    }
}

/// Test-build helpers: WAV in, received audio out.
#[cfg(feature = "test-tone")]
pub mod test_support {
    use parking_lot::Mutex;

    /// Every decoded voice sample (48 kHz mono) received by any engine in this process.
    pub static RECORDING: Mutex<Vec<f32>> = Mutex::new(Vec::new());

    pub fn load_wav(path: &str, rate: u32) -> anyhow::Result<Vec<f32>> {
        let b = std::fs::read(path)?;
        let at = b
            .windows(4)
            .position(|w| w == b"data")
            .ok_or_else(|| anyhow::anyhow!("no data chunk"))?;
        let file_rate = u32::from_le_bytes(b[24..28].try_into()?);
        anyhow::ensure!(
            file_rate == rate && u16::from_le_bytes([b[22], b[23]]) == 1,
            "need mono {rate} Hz WAV"
        );
        Ok(b[at + 8..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
            .collect())
    }

    pub fn write_wav(path: &str, samples: &[f32]) -> std::io::Result<()> {
        let data: Vec<u8> = samples
            .iter()
            .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
            .collect();
        let mut h = Vec::with_capacity(44 + data.len());
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&[16, 0, 0, 0, 1, 0, 1, 0]);
        h.extend_from_slice(&48_000u32.to_le_bytes());
        h.extend_from_slice(&96_000u32.to_le_bytes());
        h.extend_from_slice(&[2, 0, 16, 0]);
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&data);
        std::fs::write(path, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_ratio() {
        let mut r = Resampler::new(44_100, 48_000);
        let mut n = 0;
        r.push(&vec![0.5; 44_100], |_| n += 1);
        assert!((n as i32 - 48_000).abs() < 3, "{n}");
    }

    fn shared() -> Shared {
        Shared {
            running: AtomicBool::new(true),
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            ptt_down: AtomicBool::new(false),
            push_to_talk: AtomicBool::new(false),
            ptt_vk: AtomicU32::new(0),
            vad_threshold: AtomicU32::new(0),
            ns: AtomicBool::new(true),
            ns_level: AtomicU8::new(1),
            agc: AtomicBool::new(true),
            mic_gain_db: AtomicU32::new(0.0f32.to_bits()),
            quality: AtomicU8::new(1),
            adaptive_bps: AtomicU32::new(0),
            loopback: AtomicBool::new(false),
            input_rate: AtomicU32::new(RATE),
            output_rate: AtomicU32::new(RATE),
            bitrate_bps: AtomicU32::new(72_000),
            aec: AtomicBool::new(true),
            self_level: AtomicU32::new(0),
            transmitting: AtomicBool::new(false),
            mixer: Mutex::new(Mixer::default()),
        }
    }

    #[test]
    fn decode_jitter_and_pan() {
        let sh = shared();
        let peer = Id([9; 32]);
        sh.mixer.lock().pans.insert(peer, 1.0); // hard right
        let mut enc =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let sine: Vec<f32> = (0..FRAME20)
            .map(|i| (i as f32 * 0.06).sin() * 0.5)
            .collect();
        for seq in 0u16..6 {
            if seq == 3 {
                continue; // lost packet: must be concealed, not a hole
            }
            let mut dg = vec![DG_VOICE];
            dg.extend_from_slice(&seq.to_le_bytes());
            dg.extend(enc.encode_vec_float(&sine, 1000).unwrap());
            receive_into(&sh, peer, &dg);
        }
        receive_into(&sh, peer, &[DG_VOICE, 1, 0, 0xff]); // late duplicate: ignored
        // a burst beyond target+slack is trimmed to the target: no built-up latency
        let queued = sh.mixer.lock().peers[&peer].queue.len();
        assert!((FRAME20..=TARGET_MIN + SLACK).contains(&queued), "{queued}");
        let (mut rb_tx, _rb_rx) = HeapRb::<f32>::new(RATE as usize).split();
        let mut out = Vec::new();
        let mut mono = Vec::new();
        mix(&sh, queued, &mut out, &mut mono, &mut rb_tx);
        let (l, r): (f32, f32) = out
            .chunks(2)
            .fold((0.0, 0.0), |(l, r), c| (l + c[0].abs(), r + c[1].abs()));
        assert!(r > 10.0 && l < r * 0.01, "panned right: l={l} r={r}");
        assert!(out.iter().all(|s| s.abs() <= 1.0));
    }

    #[test]
    fn stream_jitter_adapts() {
        let sh = shared();
        let peer = Id([7; 32]);
        let mut enc = StreamAudioEncoder::new().unwrap();
        let pcm = vec![0.1f32; FRAME20 * 2];
        let target = |sh: &Shared| sh.mixer.lock().streams[&peer].target;
        for _ in 0..3 {
            receive_stream_into(&sh, peer, &enc.encode(&pcm).unwrap());
        }
        assert_eq!(target(&sh), STREAM_TARGET);
        let (mut rb_tx, _rb_rx) = HeapRb::<f32>::new(RATE as usize).split();
        let mut out = Vec::new();
        let mut mono = Vec::new();
        mix(&sh, FRAME20 * 4, &mut out, &mut mono, &mut rb_tx); // asks for more than is queued
        assert_eq!(target(&sh), STREAM_TARGET + FRAME20 * 2, "underrun grows the cushion");
        // a long calm period shrinks it back, never below the floor
        for _ in 0..12 {
            receive_stream_into(&sh, peer, &enc.encode(&pcm).unwrap());
        }
        for _ in 0..(CALM_SAMPLES / FRAME20 * 3) {
            receive_stream_into(&sh, peer, &enc.encode(&pcm).unwrap());
            mix(&sh, FRAME20, &mut out, &mut mono, &mut rb_tx);
        }
        assert_eq!(target(&sh), STREAM_TARGET);
    }

    /// The far end plays through our speaker and leaks back into the mic (delayed, quieter).
    /// With AEC on, that echo must be strongly suppressed; with it off, it passes through.
    fn echo_residual_db(aec: bool) -> f32 {
        let mut apm = sonora::AudioProcessing::builder()
            .config(apm_config(aec))
            .capture_config(sonora::StreamConfig::new(RATE, 1))
            .render_config(sonora::StreamConfig::new(RATE, 1))
            .build();
        // speech-like: broadband noise with a syllable-rate envelope (deterministic LCG)
        let mut seed = 12345u32;
        let far: Vec<f32> = (0..RATE as usize * 8)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                let t = i as f32 / RATE as f32;
                n * 0.3 * (0.3 + 0.7 * (t * 4.0 * std::f32::consts::TAU).sin().abs())
            })
            .collect();
        let delay = 30 * RATE as usize / 1000;
        let (mut out, mut sink) = ([0f32; FRAME10], [0f32; FRAME10]);
        let (mut e_in, mut e_out) = (0f64, 0f64);
        for (k, chunk) in far.chunks(FRAME10).enumerate() {
            let mic: Vec<f32> = (0..FRAME10)
                .map(|j| {
                    let i = k * FRAME10 + j;
                    if i >= delay {
                        far[i - delay] * 0.5
                    } else {
                        0.0
                    }
                })
                .collect();
            apm.process_render_f32(&[chunk], &mut [&mut sink[..]])
                .unwrap();
            apm.process_capture_f32(&[&mic], &mut [&mut out]).unwrap();
            if k > 400 {
                // after 4 s of convergence
                e_in += mic.iter().map(|x| (*x as f64).powi(2)).sum::<f64>();
                e_out += out.iter().map(|x| (*x as f64).powi(2)).sum::<f64>();
            }
        }
        (10.0 * (e_out.max(1e-12) / e_in).log10()) as f32
    }

    #[test]
    fn echo_cancellation_removes_speaker_leak() {
        let (on, off) = (echo_residual_db(true), echo_residual_db(false));
        eprintln!("echo residual: aec on {on:.1} dB, off {off:.1} dB");
        assert!(
            on < -20.0,
            "AEC should remove >20 dB of echo, got {on:.1} dB"
        );
        assert!(on < off - 15.0);
    }

    #[test]
    fn rnnoise_removes_steady_noise() {
        let mut rnn = nnnoiseless::DenoiseState::new();
        let mut seed = 7u32;
        let (mut e_in, mut e_out) = (0f64, 0f64);
        for k in 0..300 {
            let mut f = [0f32; FRAME10];
            for x in f.iter_mut() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *x = ((seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * 0.05;
            }
            let before: f64 = f.iter().map(|x| (*x as f64).powi(2)).sum();
            let vad = denoise(&mut rnn, &mut f, 1.0);
            if k > 50 {
                e_in += before;
                e_out += f.iter().map(|x| (*x as f64).powi(2)).sum::<f64>();
                assert!(vad < VAD_SPEECH, "white noise is not speech");
            }
        }
        let db = 10.0 * (e_out / e_in).log10();
        eprintln!("rnnoise on white noise: {db:.1} dB");
        // broadband white noise is the hardest case for RNNoise; what matters most is that it is
        // never classified as speech, so the voice gate stays shut and nothing is sent at all
        assert!(db < -6.0, "{db}");
    }

    #[test]
    fn ptt_key_map() {
        assert_eq!(virtual_key("KeyV"), 0x56);
        assert_eq!(virtual_key("Digit1"), 0x31);
        assert_eq!(virtual_key("F13"), 0x7C);
        assert_eq!(virtual_key("Mouse4"), 0x05);
        assert_eq!(virtual_key("Keyv"), 0);
    }

    #[test]
    fn level_scale() {
        assert_eq!(level_of(&[0.0; 10]), 0.0);
        assert!(level_of(&[1.0; 10]) > 0.99);
    }

    #[test]
    fn resampler_downsample_and_afk_wraparound() {
        let mut r = Resampler::new(96_000, 48_000);
        let mut n = 0;
        r.push(&vec![0.25; 96_000], |_| n += 1);
        assert!((n as i32 - 48_000).abs() < 4, "{n}");

        // Simulate a peer returning after >11 minutes of silence (seq wrapped past 32768)
        let sh = shared();
        let peer = Id([4; 32]);
        sh.mixer.lock().pans.insert(peer, 0.0);
        let mut enc =
            opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let sine: Vec<f32> = (0..FRAME20).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
        let mut dg0 = vec![DG_VOICE, 0, 0];
        dg0.extend(enc.encode_vec_float(&sine, 1000).unwrap());
        receive_into(&sh, peer, &dg0);
        {
            let mut m = sh.mixer.lock();
            m.peers.get_mut(&peer).unwrap().last_heard -= Duration::from_secs(660);
        }
        // seq = 33000 -> wrapping_sub(0) as i16 is negative, yet >2s AFK must reset and decode
        let mut dg1 = vec![DG_VOICE];
        dg1.extend_from_slice(&33_000u16.to_le_bytes());
        dg1.extend(enc.encode_vec_float(&sine, 1000).unwrap());
        receive_into(&sh, peer, &dg1);
        assert!(sh.mixer.lock().peers[&peer].queue.len() >= FRAME20);
    }
}
