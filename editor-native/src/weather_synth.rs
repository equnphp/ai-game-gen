//! 48 kHz 单声道环境声；状态跨音频缓冲区保留，不依赖系统随机数。

use crate::weather_sound::Mix;

const RATE: f32 = 48_000.0;

pub(crate) struct Synth {
    rng: u32,
    rain_gain: f32,
    wind_gain: f32,
    master_gain: f32,
    wind_low: f32,
    wind_slow: f32,
    rain_low: f32,
    rain_high: f32,
    drop_low: f32,
    thunder_low: f32,
    thunder_envelope: f32,
    last_thunder: u64,
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            rng: 0x84a5_9f13,
            rain_gain: 0.0,
            wind_gain: 0.0,
            master_gain: 0.0,
            wind_low: 0.0,
            wind_slow: 0.0,
            rain_low: 0.0,
            rain_high: 0.0,
            drop_low: 0.0,
            thunder_low: 0.0,
            thunder_envelope: 0.0,
            last_thunder: 0,
        }
    }
}

impl Synth {
    // 控制量不可信时回到静音，避免非有限值污染后续所有采样。
    fn gain(value: f32) -> f32 {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn noise(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 * (2.0 / 16_777_215.0) - 1.0
    }

    pub(crate) fn fill(&mut self, pcm: &mut [i16], mix: Mix) {
        // 空缓冲区不消费事件，下一次真正输出时仍可播放雷声。
        if pcm.is_empty() {
            return;
        }
        if mix.thunder != 0 && mix.thunder != self.last_thunder {
            self.last_thunder = mix.thunder;
            self.thunder_envelope = 1.0;
        }
        let rain = Self::gain(mix.rain);
        let wind = Self::gain(mix.wind);
        let gain = Self::gain(mix.gain);
        for sample in pcm {
            self.rain_gain += (rain - self.rain_gain) * 0.0004;
            self.wind_gain += (wind - self.wind_gain) * 0.0004;
            self.master_gain += (gain - self.master_gain) * 0.0004;
            // 零音量渐隐后归零，避免无限残留和极小浮点数。
            if gain == 0.0 && self.master_gain < 0.00001 {
                self.master_gain = 0.0;
            }

            let noise = self.noise();
            // 多级低通抑制高频混叠，并用低频差分保留自然的风声起伏。
            self.wind_low += 0.012 * (noise - self.wind_low);
            self.wind_slow += 0.0008 * (self.wind_low - self.wind_slow);
            let breeze = (self.wind_low - self.wind_slow) * 3.2;
            self.rain_low += 0.25 * (noise - self.rain_low);
            self.rain_high += 0.035 * (self.rain_low - self.rain_high);
            let rainfall = (self.rain_low - self.rain_high) * 0.42;

            // 稀疏脉冲经低通展开为雨点，输出强度与雨量共同渐变。
            let impulse = if self.rng & 0x7ff == 0 { noise } else { 0.0 };
            self.drop_low += 0.12 * (impulse - self.drop_low);
            self.thunder_low += 0.002 * (noise - self.thunder_low);
            let thunder = self.thunder_low * self.thunder_envelope * 8.0;
            self.thunder_envelope *= 1.0 - 1.0 / (RATE * 1.7);
            if self.thunder_envelope < 1.0e-6 {
                self.thunder_envelope = 0.0;
            }

            let mixed = breeze * self.wind_gain * 0.42
                + (rainfall + self.drop_low * 1.2) * self.rain_gain * 0.55
                + thunder * 0.65;
            // 连续软限幅，避免强天气或雷声叠加时产生硬截波。
            let scaled = mixed * self.master_gain;
            let limited = scaled / (1.0 + scaled.abs());
            *sample = (limited * i16::MAX as f32).round() as i16;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(rain: f32, wind: f32, thunder: u64) -> Mix {
        let mut mix = Mix::default();
        mix.rain = rain;
        mix.wind = wind;
        mix.thunder = thunder;
        mix.gain = 1.0;
        mix
    }

    #[test]
    fn initial_silence_and_invalid_gains() {
        let mut synth = Synth::default();
        let mut pcm = [1; 1024];
        synth.fill(&mut pcm, mix(0.0, 0.0, 0));
        assert!(pcm.iter().all(|&x| x == 0));
        synth.fill(&mut pcm, mix(f32::NAN, f32::INFINITY, 0));
        assert!(pcm.iter().all(|&x| x == 0));
    }

    #[test]
    fn same_samples_for_arbitrary_buffer_splits() {
        let weather = mix(0.8, 0.6, 19);
        let mut whole = vec![0; 4097];
        let mut split = vec![0; whole.len()];
        Synth::default().fill(&mut whole, weather);
        let mut synth = Synth::default();
        for part in split.chunks_mut(37) {
            synth.fill(part, weather);
        }
        assert_eq!(whole, split);
        assert!(whole.iter().any(|&x| x != 0));
    }

    #[test]
    fn thunder_triggers_only_on_new_nonzero_sequence() {
        let mut synth = Synth::default();
        synth.fill(&mut [], mix(0.0, 0.0, 7));
        assert_eq!(synth.last_thunder, 0);
        let mut pcm = [0; 100];
        synth.fill(&mut pcm, mix(0.0, 0.0, 7));
        assert!(pcm.iter().any(|&x| x != 0));
        let envelope = synth.thunder_envelope;
        synth.fill(&mut pcm, mix(0.0, 0.0, 0));
        synth.fill(&mut pcm, mix(0.0, 0.0, 7));
        assert!(synth.thunder_envelope < envelope);
        synth.fill(&mut pcm, mix(0.0, 0.0, 8));
        // 两次起音都恰好推进 100 个采样点，必须恢复到相同的包络值。
        assert_eq!(synth.last_thunder, 8);
        assert_eq!(synth.thunder_envelope, envelope);
    }

    #[test]
    fn gains_are_clamped_and_output_bounded() {
        let mut a = vec![0; 8192];
        let mut b = vec![0; a.len()];
        Synth::default().fill(&mut a, mix(100.0, -2.0, 1));
        Synth::default().fill(&mut b, mix(1.0, 0.0, 1));
        assert_eq!(a, b);
        assert!(a.iter().any(|&x| x != 0));
        assert!(a.iter().all(|&x| x != i16::MIN && x != i16::MAX));
    }

    #[test]
    fn master_gain_controls_weather_and_thunder() {
        let mut loud = vec![0; 8192];
        let mut quiet = vec![0; loud.len()];
        let mut input = mix(1.0, 1.0, 1);
        Synth::default().fill(&mut loud, input);
        input.gain = 0.25;
        Synth::default().fill(&mut quiet, input);
        let magnitude = |pcm: &[i16]| -> u64 {
            pcm.iter()
                .map(|&sample| i32::from(sample).unsigned_abs() as u64)
                .sum()
        };
        assert!(magnitude(&quiet) > 0);
        assert!(magnitude(&quiet) < magnitude(&loud));

        // 单独核对雷声也受总音量控制。
        let mut muted = vec![1; 8192];
        let mut thunder = mix(0.0, 0.0, 2);
        thunder.gain = 0.0;
        Synth::default().fill(&mut muted, thunder);
        assert!(muted.iter().all(|&sample| sample == 0));
    }

    #[test]
    fn zero_and_invalid_master_gain_fade_to_silence() {
        for gain in [0.0, f32::NAN, f32::INFINITY, -1.0] {
            let mut synth = Synth::default();
            let mut audible = [0; 4096];
            synth.fill(&mut audible, mix(1.0, 1.0, 1));
            assert!(audible.iter().any(|&sample| sample != 0));
            let mut muted = vec![1; 48_000];
            let mut input = mix(1.0, 1.0, 2);
            input.gain = gain;
            synth.fill(&mut muted, input);
            assert_eq!(synth.master_gain, 0.0);
            assert!(muted[47_000..].iter().all(|&sample| sample == 0));
        }
    }
}
