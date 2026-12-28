//! 仅消费已提交时钟的表现层。静音、后台和失败不反写任何游戏状态。
use crate::{weather::Settings, weather_acoustics::Thunder, weather_output::Output};
#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Mix {
    pub rain: f32,
    pub wind: f32,
    pub gain: f32,
    pub thunder: u64,
}
#[derive(Default)]
struct Track {
    last: Option<(Settings, u64, u32, usize)>,
    thunder: Thunder,
}
impl Track {
    fn stop(&mut self) {
        self.last = None;
        self.thunder.reset();
    }
    fn sample(&mut self, s: Settings, tick: u64, seed: u32, region: usize, indoor: bool) -> Mix {
        // 关闭闪屏不应关闭雷声。低帧率时补采两次提交之间的脉冲，不重放跳转前的声音。
        let climate = Settings {
            lightning: true,
            ..s
        };
        let mut first = tick;
        if let Some((old, previous, key, zone)) = self.last {
            if zone != region || key != seed || s != old || tick < previous || tick - previous > 120
            {
                self.stop();
            } else {
                first = previous.saturating_add(1).min(tick);
            }
        }
        self.last = Some((s, tick, seed, region));
        for t in first..tick {
            self.thunder.update(t, climate.sample(t, seed).flash, seed);
        }
        let w = climate.sample(tick, seed);
        Mix {
            rain: w.rain,
            wind: ((w.wind.abs() - 0.18).max(0.) + 0.32 * w.snow + 0.16 * w.rain).min(1.),
            gain: if indoor { 0.12 } else { 0.48 },
            thunder: self.thunder.update(tick, w.flash, seed),
        }
    }
}

#[derive(Default)]
pub(crate) struct Ambience {
    output: Option<Output>,
    track: Track,
}
impl Ambience {
    pub fn stop(&mut self) {
        if self.track.last.is_some() {
            if let Some(out) = self.output.as_mut() {
                out.stop();
            }
            self.track.stop();
        }
    }
    pub fn update(
        &mut self,
        s: Settings,
        tick: u64,
        seed: u32,
        region: usize,
        indoor: bool,
        active: bool,
    ) {
        if !active {
            self.stop();
            return;
        }
        // 保持同一个输出流，区域切换只重置待播事件，合成器负责新旧风雨的渐变。
        let mix = self.track.sample(s, tick, seed, region, indoor);
        if self.output.is_some() || mix.rain > 0. || mix.wind > 0. || mix.thunder != 0 {
            self.output.get_or_insert_with(Output::default).set(mix);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lightning_is_visual_and_low_fps_preserves_one_rumble() {
        let s = Settings {
            mode: 4,
            lightning: false,
            ..Default::default()
        };
        let visual = Settings {
            lightning: true,
            ..s
        };
        let t = (0..20_000)
            .find(|t| visual.sample(*t, 4).flash > 0.)
            .unwrap();
        assert_eq!(s.sample(t, 4).flash, 0.);
        let mut a = Track::default();
        let outside = a.sample(s, t - 1, 4, 0, false);
        let inside = a.sample(s, t + 9, 4, 0, true);
        assert!(inside.gain < outside.gain && inside.rain > 0. && inside.thunder == 0);
        assert_eq!(a.sample(s, t + 90, 4, 0, true).thunder, 1);
        assert_eq!(a.sample(s, t + 90, 4, 1, true).thunder, 0);
        let mut b = Track::default();
        b.sample(s, t, 4, 0, false);
        b.stop();
        assert_eq!(b.sample(s, t + 90, 4, 0, false).thunder, 0);
    }
}
