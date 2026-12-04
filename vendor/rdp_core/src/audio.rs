//! The other side's sound (channel "rdpsnd"): the server sends blocks of plain PCM,
//! they wait here in a short buffer, and the program's loudspeaker takes them out at
//! its own pace ([`Audio::pull`]) – at its own sample rate and number of channels,
//! converted here. The buffer is kept short: sound that lags behind the picture is
//! worse than a gap, so a backlog after a stall is thrown away.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ironrdp_rdpsnd::client::RdpsndClientHandler;
use ironrdp_rdpsnd::pdu::{AudioFormat, AudioFormatFlags, PitchPdu, VolumePdu, WaveFormat};

/// How much is gathered before playing starts (and again after running dry).
const PRIME: Duration = Duration::from_millis(80);
/// More than this waiting: the oldest goes.
const MOST: Duration = Duration::from_millis(600);

#[derive(Debug)]
struct Sound {
    rate: u32,
    channels: usize,
    /// Interleaved samples, -1.0 … 1.0.
    samples: VecDeque<f32>,
    /// Where between the first and the second frame playing stands (resampling).
    pos: f64,
    /// Enough is there to play (else silence until it is).
    playing: bool,
    volume: (f32, f32),
}

impl Default for Sound {
    fn default() -> Self {
        Sound { rate: 44_100, channels: 2, samples: VecDeque::new(), pos: 0.0, playing: false, volume: (1.0, 1.0) }
    }
}

impl Sound {
    fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1)
    }

    fn buffered(&self) -> Duration {
        Duration::from_secs_f64(self.frames() as f64 / self.rate.max(1) as f64)
    }
}

/// The sound of one session, shared between the connection and the loudspeaker.
#[derive(Clone, Debug, Default)]
pub struct Audio(Arc<Mutex<Sound>>);

impl Audio {
    /// A block of 16-bit little-endian PCM came.
    pub fn push(&self, rate: u32, channels: u16, pcm: &[u8]) {
        let channels = channels.max(1) as usize;
        let mut s = self.0.lock().unwrap();
        if s.rate != rate || s.channels != channels {
            // Another format: what waits in the old one is not mixed in.
            *s = Sound { rate, channels, volume: s.volume, ..Default::default() };
        }
        s.samples.extend(pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0));
        let most = (MOST.as_secs_f64() * rate as f64) as usize * channels;
        if s.samples.len() > most {
            let drop = s.samples.len() - most;
            let drop = drop - drop % channels;
            s.samples.drain(..drop);
        }
    }

    /// How long what waits takes to play.
    pub fn buffered(&self) -> Duration {
        self.0.lock().unwrap().buffered()
    }

    /// Fills `out` (interleaved, `channels` per frame, at `rate`) with what is there;
    /// silence where nothing is. Returns the number of frames that had sound.
    pub fn pull(&self, out: &mut [f32], rate: u32, channels: usize) -> usize {
        let channels = channels.max(1);
        let mut s = self.0.lock().unwrap();
        if !s.playing && s.buffered() >= PRIME {
            s.playing = true;
        }
        let frames_out = out.len() / channels;
        let src_ch = s.channels.max(1);
        let step = s.rate as f64 / rate.max(1) as f64;
        let (vl, vr) = s.volume;
        let mut played = 0;
        for f in 0..frames_out {
            let i = s.pos.floor() as usize;
            if !s.playing || (i + 1) >= s.frames() {
                // Ran dry: silence, and gather again before going on.
                s.playing = false;
                out[f * channels..(f + 1) * channels].fill(0.0);
                continue;
            }
            let t = (s.pos - i as f64) as f32;
            for c in 0..channels {
                let v = if channels == 1 && src_ch > 1 {
                    // Both sides into one loudspeaker.
                    (0..src_ch).map(|k| lerp(&s.samples, i, src_ch, k, t)).sum::<f32>() / src_ch as f32
                } else {
                    lerp(&s.samples, i, src_ch, c.min(src_ch - 1), t)
                };
                let gain = if c % 2 == 0 { vl } else { vr };
                out[f * channels + c] = v * gain;
            }
            s.pos += step;
            played += 1;
        }
        let used = s.pos.floor() as usize;
        let used = used.min(s.frames());
        s.samples.drain(..used * src_ch);
        s.pos -= used as f64;
        played
    }

    fn clear(&self) {
        let mut s = self.0.lock().unwrap();
        s.samples.clear();
        s.pos = 0.0;
        s.playing = false;
    }
}

fn lerp(samples: &VecDeque<f32>, frame: usize, channels: usize, c: usize, t: f32) -> f32 {
    let a = samples[frame * channels + c];
    let b = samples[(frame + 1) * channels + c];
    a + (b - a) * t
}

/// What the server is told: plain PCM in the rates Windows and xrdp send, so nothing
/// needs decoding here.
pub(crate) struct SoundSink {
    audio: Audio,
    formats: Vec<AudioFormat>,
}

impl std::fmt::Debug for SoundSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SoundSink")
    }
}

impl SoundSink {
    pub(crate) fn new(audio: Audio) -> Self {
        let pcm = |rate: u32, channels: u16| AudioFormat {
            format: WaveFormat::PCM,
            n_channels: channels,
            n_samples_per_sec: rate,
            n_avg_bytes_per_sec: rate * u32::from(channels) * 2,
            n_block_align: channels * 2,
            bits_per_sample: 16,
            data: None,
        };
        SoundSink { audio, formats: vec![pcm(44_100, 2), pcm(48_000, 2), pcm(22_050, 2), pcm(44_100, 1), pcm(22_050, 1)] }
    }
}

impl RdpsndClientHandler for SoundSink {
    fn get_flags(&self) -> AudioFormatFlags {
        AudioFormatFlags::ALIVE | AudioFormatFlags::VOLUME
    }

    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn wave(&mut self, format: &AudioFormat, _ts: u32, data: Cow<'_, [u8]>) {
        if format.format == WaveFormat::PCM && format.bits_per_sample == 16 {
            self.audio.push(format.n_samples_per_sec, format.n_channels, &data);
        }
    }

    fn playback_latency(&self) -> Duration {
        self.audio.buffered()
    }

    fn set_volume(&mut self, volume: VolumePdu) {
        let g = |v: u16| f32::from(v) / f32::from(u16::MAX);
        self.audio.0.lock().unwrap().volume = (g(volume.volume_left), g(volume.volume_right));
    }

    fn set_pitch(&mut self, _pitch: PitchPdu) {}

    fn close(&mut self) {
        self.audio.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(frames: usize, channels: usize, value: i16) -> Vec<u8> {
        std::iter::repeat_n(value.to_le_bytes(), frames * channels).flatten().collect()
    }

    #[test]
    fn sound_waits_until_there_is_enough_then_plays_and_runs_dry_quietly() {
        let a = Audio::default();
        let mut out = vec![9.0; 2 * 441];
        // 40 ms: not yet.
        a.push(44_100, 2, &pcm(1764, 2, 16384));
        assert_eq!(a.pull(&mut out, 44_100, 2), 0);
        assert!(out.iter().all(|v| *v == 0.0));
        // 120 ms: plays, at the same rate one to one.
        a.push(44_100, 2, &pcm(3528, 2, 16384));
        assert_eq!(a.pull(&mut out, 44_100, 2), 441);
        assert!(out.iter().all(|v| (*v - 0.5).abs() < 1e-6));
        // Played out, then silence.
        let mut long = vec![9.0; 2 * 10_000];
        let n = a.pull(&mut long, 44_100, 2);
        assert!(n < 5292 && n > 4800, "{n}");
        assert!(long[long.len() - 2..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn other_rates_and_channels_are_converted() {
        let a = Audio::default();
        a.push(22_050, 1, &pcm(22_050, 1, -16384));
        let mut out = vec![0.0; 2 * 4800];
        // Mono 22.05 kHz onto a stereo 48 kHz loudspeaker: both sides, about twice the frames.
        assert_eq!(a.pull(&mut out, 48_000, 2), 4800);
        assert!(out.iter().all(|v| (*v + 0.5).abs() < 1e-6));
        // A second came, the newest 0.6 s were kept, 0.1 s of them is played.
        let left = a.buffered().as_secs_f64();
        assert!((left - 0.5).abs() < 0.01, "{left}");
    }

    #[test]
    fn a_backlog_is_thrown_away_and_volume_applies() {
        let a = Audio::default();
        a.push(44_100, 2, &pcm(44_100 * 3, 2, 1000));
        assert!(a.buffered() <= MOST);
        let mut sink = SoundSink::new(a.clone());
        sink.set_volume(VolumePdu { volume_left: u16::MAX, volume_right: 0 });
        let mut out = vec![0.0; 2 * 100];
        a.pull(&mut out, 44_100, 2);
        assert!(out[0] > 0.0 && out[1] == 0.0);
    }
}
