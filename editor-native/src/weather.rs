//! 固定步、无状态天气采样；输出只影响表现，不改变游戏规则。
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Weather {
    pub rain: f32,
    pub snow: f32,
    pub fog: f32,
    pub cloud: f32,
    pub flash: f32,
    pub wet: f32,
    pub frost: f32,
    pub wind: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Settings {
    pub mode: u8,
    pub strength: u8,
    pub wind: i8,
    pub period: u16,
    pub lightning: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: 0,
            strength: 65,
            wind: 0,
            period: 90,
            lightning: false,
        }
    }
}

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            mode: u8,
            strength: u8,
            wind: i8,
            period: u16,
            lightning: bool,
        }
        let v = Fields::deserialize(deserializer)?;
        let value = Self {
            mode: v.mode,
            strength: v.strength,
            wind: v.wind,
            period: v.period,
            lightning: v.lightning,
        };
        if !value.valid() {
            return Err(serde::de::Error::custom("无效天气设置"));
        }
        Ok(value)
    }
}

// 整数域混合保证大 tick 和不同平台的相位选择可重现。
fn random(stage: u64, seed: u32) -> u64 {
    let mut x = stage ^ u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        0.
    }
}
fn smooth(t: f32) -> f32 {
    let t = unit(t);
    t * t * (3. - 2. * t)
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// 各阶段由固定目标定义，不依赖调用顺序或前一次采样。
fn target(mode: u8, strength: f32) -> Weather {
    let mut w = Weather::default();
    match mode {
        2 => w.cloud = 0.82 * strength,
        3 => {
            w.cloud = 0.84 * strength;
            w.rain = strength;
            w.fog = 0.20 * strength;
        }
        4 => {
            w.cloud = strength;
            w.rain = strength;
            w.fog = 0.30 * strength;
        }
        5 => {
            w.cloud = 0.75 * strength;
            w.snow = strength;
            w.fog = 0.18 * strength;
        }
        6 => {
            w.cloud = 0.45 * strength;
            w.fog = strength;
        }
        _ => {}
    }
    w
}

impl Settings {
    pub fn valid(&self) -> bool {
        self.mode <= 6
            && self.strength <= 100
            && (-100..=100).contains(&self.wind)
            && (15..=300).contains(&self.period)
    }

    pub fn sample(&self, tick: u64, seed: u32) -> Weather {
        if !self.valid() {
            return Weather::default();
        }
        let period = u64::from(self.period) * 60;
        let stage = tick / period;
        // 先稳定维持当前天气，再用阶段末尾的 40% 过渡，避免整段时间都处于混合态。
        let phase = (tick % period) as f32 / period as f32;
        let t = smooth((phase - 0.6) / 0.4);
        let strength = f32::from(self.strength) / 100.;
        let weather = |index: u64| {
            let mode = if self.mode == 0 {
                // 晴、阴更常见。雷暴默认只有强降水，闪电需要用户单独开启。
                [1, 1, 2, 2, 3, 3, 4, 5, 6][(random(index, seed) % 9) as usize]
            } else {
                self.mode
            };
            (mode, target(mode, strength))
        };
        let (mode_a, a) = weather(stage);
        let (mode_b, b) = weather(stage + 1);
        let mut w = Weather {
            rain: mix(a.rain, b.rain, t),
            snow: mix(a.snow, b.snow, t),
            fog: mix(a.fog, b.fog, t),
            cloud: mix(a.cloud, b.cloud, t),
            ..Weather::default()
        };
        // 有限历史核在阶段边界连续：雨停后保留湿润，雪停后逐阶段消融。
        let memory = |index: u64, snow: bool| {
            let mut total = 0.;
            for (age, weight) in [0.5, 0.25, 0.125, 0.125].into_iter().enumerate() {
                let past = weather(index.saturating_sub(age as u64)).1;
                total += if snow { past.snow } else { past.rain } * weight;
            }
            total
        };
        w.wet = mix(memory(stage, false), memory(stage + 1, false), t);
        w.frost = mix(memory(stage, true), memory(stage + 1, true), t);
        // 两个独立周期按整数求余，避免长时间运行时浮点时间失去精度。
        let a = (tick % 720) as f32 * std::f32::consts::TAU / 720.;
        let b = (tick % 1931) as f32 * std::f32::consts::TAU / 1931.;
        w.wind = (f32::from(self.wind) / 100. + strength * (0.12 * a.sin() + 0.06 * b.sin()))
            .clamp(-1., 1.);
        if self.lightning && strength >= 0.35 {
            let storm = mix(
                if mode_a == 4 { 1. } else { 0. },
                if mode_b == 4 { 1. } else { 0. },
                t,
            );
            // 每十二秒最多一次，闪电从零上升再回零，低强度不会出现闪光。
            let bucket = tick / 720;
            let offset = random(bucket, seed ^ 0xa17e_21d5) % 600 + 60;
            let elapsed = (tick % 720) as i64 - offset as i64;
            if (0..=6).contains(&elapsed) && random(bucket, seed ^ 0x58d2_6eaf) % 3 == 0 {
                let pulse = (1. - ((elapsed as f32 - 3.) / 3.).abs()).max(0.);
                w.flash = pulse * storm * strength * 0.65;
            }
        }
        w
    }
}

impl Weather {
    pub fn apply(&self, mut sky: crate::sky_cycle::Sky) -> crate::sky_cycle::Sky {
        let cloud = unit(self.cloud);
        let fog = unit(self.fog);
        let flash = unit(self.flash);
        // 对既有昼夜光做衰减，夜间雾色跟随原天空亮度，避免雾把夜景照成白昼。
        let brightness = ((sky.ambient[0] + sky.ambient[1] + sky.ambient[2]) / 3.).clamp(0., 1.);
        for i in 0..3 {
            sky.sun[i] *= 1. - 0.72 * cloud;
            sky.ambient[i] =
                (sky.ambient[i] * (1. - 0.16 * cloud) + flash * [0.24, 0.27, 0.32][i]).max(0.025);
            let haze = [0.62, 0.67, 0.72][i] * (0.23 + 0.77 * brightness);
            sky.fog[i] = mix(sky.fog[i], haze, fog * 0.7).clamp(0., 1.);
        }
        sky
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_reject_bad_values_and_unknown_fields() {
        let settings = Settings::default();
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        for bad in [
            r#"{"mode":7,"strength":50,"wind":0,"period":90,"lightning":false}"#,
            r#"{"mode":0,"strength":101,"wind":0,"period":90,"lightning":false}"#,
            r#"{"mode":0,"strength":50,"wind":-101,"period":90,"lightning":false}"#,
            r#"{"mode":0,"strength":50,"wind":0,"period":14,"lightning":false}"#,
            r#"{"mode":0,"strength":50,"wind":0,"period":90,"lightning":false,"extra":1}"#,
        ] {
            assert!(serde_json::from_str::<Settings>(bad).is_err());
        }
    }

    #[test]
    fn deterministic_bounded_at_extreme_ticks_and_stage_boundaries() {
        let s = Settings {
            lightning: true,
            ..Default::default()
        };
        for tick in [0, 1, 5399, 5400, 5401, u64::MAX - 1, u64::MAX] {
            let w = s.sample(tick, 123);
            assert_eq!(w, s.sample(tick, 123));
            for n in [w.rain, w.snow, w.fog, w.cloud, w.flash, w.wet, w.frost] {
                assert!(n.is_finite() && (0. ..=1.).contains(&n));
            }
            assert!((-1. ..=1.).contains(&w.wind));
        }
        let a = s.sample(5399, 12);
        let b = s.sample(5400, 12);
        for (x, y) in [
            (a.rain, b.rain),
            (a.snow, b.snow),
            (a.wet, b.wet),
            (a.frost, b.frost),
            (a.cloud, b.cloud),
        ] {
            assert!((x - y).abs() < 0.01);
        }
    }

    #[test]
    fn flash_is_opt_in_and_low_strength_is_quiet() {
        let mut s = Settings {
            mode: 4,
            strength: 34,
            lightning: true,
            ..Default::default()
        };
        for tick in 0..10_000 {
            assert_eq!(s.sample(tick, 4).flash, 0.);
        }
        s.strength = 100;
        assert!((0..20_000).any(|tick| s.sample(tick, 4).flash > 0.));
        s.lightning = false;
        assert!((0..20_000).all(|tick| s.sample(tick, 4).flash == 0.));
    }

    #[test]
    fn wet_and_frost_outlast_automatic_precipitation() {
        let s = Settings {
            period: 15,
            strength: 100,
            ..Default::default()
        };
        let mut wet_tail = false;
        let mut snow_tail = false;
        for stage in 3..200 {
            let w = s.sample(stage * 900, 19);
            wet_tail |= w.rain == 0. && w.wet > 0.;
            snow_tail |= w.snow == 0. && w.frost > 0.;
        }
        assert!(wet_tail && snow_tail);
    }

    #[test]
    fn night_stays_readable_and_sun_direction_does_not_change() {
        let sky = crate::sky_cycle::sample(0., 0.);
        let out = Weather {
            cloud: 1.,
            fog: 1.,
            ..Default::default()
        }
        .apply(sky);
        assert_eq!(out.direction, sky.direction);
        assert!(out.ambient.iter().all(|&v| v >= 0.025));
        assert!(out.fog.iter().all(|&v| (0. ..=1.).contains(&v)));
    }
}
