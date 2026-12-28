//! 只消费已发生的开枪和爆炸事件。音频丢失或设备故障不能改变命中、弹道或敌人感知。
use super::Gun;

#[derive(Clone, Copy)]
enum Source {
    Shot(Gun),
    Blast,
    Warning,
}

#[derive(Default)]
pub(super) struct GunAudio {
    #[cfg(target_os = "android")]
    output: Option<device::Output>,
}

impl GunAudio {
    /// 每帧在推进战斗前调用。活动代次改变时连同积压的事件和反射尾音一起丢弃。
    pub(super) fn active(&mut self, on: bool) {
        #[cfg(target_os = "android")]
        {
            if !on || self.output.as_ref().is_some_and(|v| !v.current()) {
                self.output = None;
            }
            if on {
                self.output
                    .get_or_insert_with(device::Output::new)
                    .heartbeat();
            }
        }
        #[cfg(not(target_os = "android"))]
        let _ = on;
    }

    fn emit(&mut self, source: Source, dist: f32, pan: f32, blocked: bool) {
        #[cfg(target_os = "android")]
        if let Some(out) = &self.output {
            out.push(source, dist, pan, blocked);
        }
        #[cfg(not(target_os = "android"))]
        let _ = (source, dist, pan, blocked);
    }

    pub(super) fn shot(&mut self, gun: Gun, dist: f32, pan: f32, blocked: bool) {
        self.emit(Source::Shot(gun), dist, pan, blocked);
    }
    pub(super) fn blast(&mut self, dist: f32, pan: f32, blocked: bool) {
        self.emit(Source::Blast, dist, pan, blocked);
    }
    /// 来雷提示由调用方按危险状态边沿触发，不按渲染帧重复。
    pub(super) fn warn(&mut self, dist: f32, pan: f32) {
        self.emit(Source::Warning, dist, pan, false);
    }
}

#[cfg(any(test, target_os = "android"))]
mod synth {
    use super::{Gun, Source};
    use std::f32::consts::TAU;

    pub(super) const RATE: usize = 48_000;
    const LIMIT: usize = 24;

    struct Voice {
        source: Source,
        stereo: [f32; 2],
        filter: f32,
        age: usize,
        duration: usize,
        rng: u32,
        phase: f32,
        pitch: f32,
        fast: f32,
        slow: f32,
        muffled: f32,
        attack: f32,
        body: f32,
        decay: f32,
        bolt: f32,
        bolt_time: usize,
    }

    impl Voice {
        fn new(source: Source, dist: f32, pan: f32, blocked: bool, seed: u32) -> Self {
            // 振膜基频、枪口瞬态、主体衰减时间、枪机回位时刻、近场强度均独立设定。
            let (hz, attack, ms, bolt, gain) = match source {
                Source::Shot(Gun::Mp5) => (186., 1.02, 31., 32, 0.86),
                Source::Shot(Gun::Ak47) => (117., 1.43, 59., 48, 1.14),
                Source::Shot(Gun::Pulse) => (329., 0.81, 43., 28, 0.88),
                Source::Shot(Gun::Rail) => (86., 1.58, 92., 88, 1.21),
                Source::Blast => (52., 1.95, 275., 0, 1.38),
                Source::Warning => (1630., 0., 48., 0, 0.66),
            };
            let spread = pan.clamp(-1., 1.) * 0.93;
            let radius = if matches!(source, Source::Blast | Source::Warning) {
                13.
            } else {
                7.5
            };
            let level = gain / (1. + dist / radius) * if blocked { 0.34 } else { 1. };
            let scale = (RATE / 1000) as f32;
            // 同一枪型每发有少量音高与噪声变化，固定的事件顺序可离线重演。
            let jitter = if matches!(source, Source::Warning) {
                1.
            } else {
                0.967 + (seed & 255) as f32 * 0.00026
            };
            Self {
                source,
                stereo: [
                    level * (0.5 - spread * 0.5).sqrt(),
                    level * (0.5 + spread * 0.5).sqrt(),
                ],
                filter: if blocked {
                    0.065
                } else {
                    0.91 / (1. + 0.033 * dist)
                },
                age: 0,
                duration: (6. * ms * scale) as usize,
                rng: seed.max(1),
                phase: 0.,
                pitch: hz * TAU * jitter / RATE as f32,
                fast: 0.,
                slow: 0.,
                muffled: 0.,
                attack,
                body: 1.,
                decay: (-1.0_f32 / (ms * scale)).exp(),
                bolt: 0.,
                bolt_time: bolt * (RATE / 1000),
            }
        }

        fn sample(&mut self) -> [f32; 2] {
            let i = self.age;
            self.age += 1;
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 17;
            self.rng ^= self.rng << 5;
            let n = (self.rng as i32) as f32 / 2147483648.;
            self.fast += (n - self.fast) * 0.29;
            self.slow += (n - self.slow) * 0.026;
            self.phase += self.pitch * (1. + 1.19 * self.attack);
            if self.phase >= TAU {
                self.phase -= TAU;
            }
            let wave = self.phase.sin();
            let v = match self.source {
                Source::Shot(_) => {
                    if i == self.bolt_time || i == self.bolt_time + 532 {
                        self.bolt = if i == self.bolt_time { 0.31 } else { 0.18 };
                    }
                    let clack = (n - self.fast) * self.bolt;
                    self.bolt *= 0.994;
                    self.attack * (0.85 * n + 0.55 * self.fast)
                        + self.body * (0.43 * wave + 0.85 * self.fast + 0.61 * self.slow)
                        + clack
                }
                // 兼顾耳机的低频冲击和手机小扬声器的中频泛音与碎屑尾音。
                Source::Blast => {
                    self.attack * n
                        + self.body
                            * (0.47 * wave
                                + 0.22 * (self.phase * 3.).sin()
                                + 2.68 * self.slow
                                + self.body * 0.86 * self.fast)
                }
                Source::Warning => wave * self.body * 0.52,
            };
            self.body *= self.decay;
            self.attack *= 0.9971;
            let envelope = (i as f32 / 12.).min(1.) * ((self.duration - i) as f32 / 256.).min(1.);
            self.muffled += (v * envelope - self.muffled) * self.filter;
            self.stereo.map(|level| level * self.muffled)
        }
    }

    pub(super) struct Mixer {
        voices: Vec<Voice>,
        delay: Vec<[f32; 2]>,
        cursor: usize,
        seed: u32,
        tail: usize,
        reflection: [f32; 2],
    }

    impl Default for Mixer {
        fn default() -> Self {
            Self {
                voices: Vec::with_capacity(LIMIT),
                delay: vec![[0.; 2]; 4483],
                cursor: 0,
                seed: 0x6d2b79f5,
                tail: 0,
                reflection: [0.; 2],
            }
        }
    }

    impl Mixer {
        pub(super) fn add(&mut self, source: Source, dist: f32, pan: f32, blocked: bool) {
            if !dist.is_finite() || !pan.is_finite() || !(0.0..=256.).contains(&dist) {
                return;
            }
            if self.voices.len() == LIMIT {
                // 密集开火时替换剩余声能最小的一路，不向实时音频线程申请额外空间。
                let energy = |v: &Voice| (v.body + v.attack) * (v.stereo[0] + v.stereo[1]);
                let mut quietest = 0;
                for i in 1..LIMIT {
                    if energy(&self.voices[i]) < energy(&self.voices[quietest]) {
                        quietest = i;
                    }
                }
                self.voices.swap_remove(quietest);
            }
            self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let v = Voice::new(source, dist, pan, blocked, self.seed);
            self.tail = self.tail.max(v.duration + RATE / 2);
            self.voices.push(v);
        }
        pub(super) fn audible(&self) -> bool {
            self.tail > 0
        }
        pub(super) fn fill(&mut self, out: &mut [[i16; 2]]) {
            for frame in out.iter_mut() {
                let mut dry = [0.; 2];
                self.voices.retain_mut(|voice| {
                    let value = voice.sample();
                    dry[0] += value[0];
                    dry[1] += value[1];
                    voice.age < voice.duration
                });
                // 两侧反射取不同的预延迟，低通后交叉反馈。尾声自然衰减，不产生无限回授。
                let n = self.delay.len();
                let wet = [
                    self.delay[self.cursor][0],
                    self.delay[(self.cursor + 1496) % n][1],
                ];
                for side in 0..2 {
                    self.reflection[side] += 0.21 * (wet[side] - self.reflection[side]);
                }
                for side in 0..2 {
                    self.delay[self.cursor][side] = dry[side] + 0.28 * self.reflection[1 - side];
                    let value = (dry[side] + 0.28 * self.reflection[side]) * 1.34;
                    frame[side] = (value / (1. + value.abs()) * 30600.) as i16;
                }
                self.cursor = (self.cursor + 1) % n;
            }
            self.tail = self.tail.saturating_sub(out.len());
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;

        fn render(src: Source, dist: f32, pan: f32, wall: bool) -> Vec<[i16; 2]> {
            let mut mixer = Mixer::default();
            mixer.add(src, dist, pan, wall);
            let mut pcm = vec![[0; 2]; RATE / 2];
            mixer.fill(&mut pcm);
            pcm
        }
        fn power(pcm: &[[i16; 2]], side: usize) -> i64 {
            pcm.iter().map(|f| i64::from(f[side]).pow(2)).sum()
        }

        #[test]
        fn stereo_distance_and_occlusion_change_real_pcm() {
            let src = Source::Shot(Gun::Mp5);
            let left = render(src, 3., -1., false);
            let right = render(src, 3., 1., false);
            assert!(power(&left, 0) > power(&left, 1) * 4);
            assert!(power(&right, 1) > power(&right, 0) * 4);
            assert!(power(&left, 0) > power(&render(src, 21., -1., false), 0));
            assert!(power(&left, 0) > power(&render(src, 3., -1., true), 0) * 2);
            assert!(power(&left[RATE / 5..], 0) > 0);
        }

        #[test]
        fn shots_differ_and_explosion_has_sustained_tail() {
            let guns = [Gun::Mp5, Gun::Ak47, Gun::Pulse, Gun::Rail]
                .map(|gun| render(Source::Shot(gun), 0., 0., false));
            for i in 0..guns.len() {
                assert!(power(&guns[i], 1) > 0);
                for j in 0..i {
                    assert_ne!(guns[i][..512], guns[j][..512]);
                }
            }
            let blast = render(Source::Blast, 0., 0., false);
            assert!(power(&blast[RATE / 3..], 0) > power(&guns[0][RATE / 3..], 0));
        }

        #[test]
        fn bad_coordinates_and_saturation_do_not_poison_mixer() {
            let mut m = Mixer::default();
            m.add(Source::Blast, f32::NAN, 0., false);
            m.add(Source::Warning, 1., f32::INFINITY, false);
            assert!(!m.audible());
            for _ in 0..100 {
                m.add(Source::Blast, 0., 0., false);
            }
            assert_eq!(m.voices.len(), LIMIT);
            let mut block = [[0; 2]; 480];
            for _ in 0..230 {
                m.fill(&mut block);
                assert!(block.iter().flatten().all(|x| x.unsigned_abs() <= 30600));
            }
            assert!(m.voices.is_empty() && !m.audible());
        }
    }
}

#[cfg(target_os = "android")]
mod device {
    use super::{
        Source,
        synth::{Mixer, RATE},
    };
    use std::{
        ffi::c_void,
        ptr,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc::{Receiver, SyncSender, sync_channel},
        },
        thread,
        time::{Duration, Instant},
    };

    struct Event {
        time: Instant,
        source: Source,
        dist: f32,
        pan: f32,
        blocked: bool,
    }
    struct Life {
        origin: Instant,
        frame_ms: AtomicU64,
        stop: AtomicBool,
        epoch: u64,
        #[cfg(test)]
        written: AtomicU64,
        #[cfg(test)]
        closed: AtomicBool,
    }
    impl Life {
        fn current(&self) -> bool {
            !self.stop.load(Ordering::Acquire)
                && self.epoch == crate::android_entry::pause_epoch()
                && (self.origin.elapsed().as_millis() as u64)
                    .saturating_sub(self.frame_ms.load(Ordering::Acquire))
                    < 750
        }
    }

    pub(super) struct Output {
        life: Arc<Life>,
        tx: SyncSender<Event>,
    }

    impl Output {
        pub(super) fn new() -> Self {
            let life = Arc::new(Life {
                origin: Instant::now(),
                frame_ms: AtomicU64::new(0),
                stop: AtomicBool::new(false),
                epoch: crate::android_entry::pause_epoch(),
                #[cfg(test)]
                written: AtomicU64::new(0),
                #[cfg(test)]
                closed: AtomicBool::new(false),
            });
            let (tx, rx) = sync_channel(48);
            let target = life.clone();
            let _ = thread::Builder::new()
                .name("gg-fps-audio".into())
                .spawn(move || run(&target, rx));
            Self { life, tx }
        }
        pub(super) fn current(&self) -> bool {
            self.life.current()
        }
        pub(super) fn heartbeat(&self) {
            self.life.frame_ms.store(
                self.life.origin.elapsed().as_millis() as u64,
                Ordering::Release,
            );
        }
        pub(super) fn push(&self, source: Source, dist: f32, pan: f32, blocked: bool) {
            if self.current() {
                let _ = self.tx.try_send(Event {
                    time: Instant::now(),
                    source,
                    dist,
                    pan,
                    blocked,
                });
            }
        }
    }

    impl Drop for Output {
        fn drop(&mut self) {
            self.life.stop.store(true, Ordering::Release);
        }
    }

    // 与天气声相同的 API 26 共享输出，帧始终为交错的 L/R 双通道有符号 16 位。
    #[link(name = "aaudio")]
    unsafe extern "C" {
        fn AAudio_createStreamBuilder(b: *mut *mut c_void) -> i32;
        fn AAudioStreamBuilder_delete(b: *mut c_void) -> i32;
        fn AAudioStreamBuilder_setDirection(b: *mut c_void, v: i32);
        fn AAudioStreamBuilder_setFormat(b: *mut c_void, v: i32);
        fn AAudioStreamBuilder_setChannelCount(b: *mut c_void, v: i32);
        fn AAudioStreamBuilder_setSampleRate(b: *mut c_void, v: i32);
        fn AAudioStreamBuilder_setSharingMode(b: *mut c_void, v: i32);
        fn AAudioStreamBuilder_setPerformanceMode(b: *mut c_void, v: i32);
        fn AAudioStreamBuilder_openStream(b: *mut c_void, s: *mut *mut c_void) -> i32;
        fn AAudioStream_getSampleRate(s: *mut c_void) -> i32;
        fn AAudioStream_getChannelCount(s: *mut c_void) -> i32;
        fn AAudioStream_getFormat(s: *mut c_void) -> i32;
        fn AAudioStream_requestStart(s: *mut c_void) -> i32;
        fn AAudioStream_write(s: *mut c_void, data: *const c_void, count: i32, timeout: i64)
        -> i32;
        fn AAudioStream_requestStop(s: *mut c_void) -> i32;
        fn AAudioStream_close(s: *mut c_void) -> i32;
    }

    struct Stream(*mut c_void);
    impl Stream {
        fn open() -> Option<Self> {
            // 单一工作线程拥有全部句柄；实际协商结果不符时关闭，不把声道数当帧数。
            unsafe {
                let mut b = ptr::null_mut();
                if AAudio_createStreamBuilder(&mut b) != 0 || b.is_null() {
                    return None;
                }
                AAudioStreamBuilder_setDirection(b, 0);
                AAudioStreamBuilder_setSharingMode(b, 1);
                AAudioStreamBuilder_setPerformanceMode(b, 12); // LOW_LATENCY
                AAudioStreamBuilder_setFormat(b, 1);
                AAudioStreamBuilder_setChannelCount(b, 2);
                AAudioStreamBuilder_setSampleRate(b, RATE as i32);
                let mut raw = ptr::null_mut();
                let result = AAudioStreamBuilder_openStream(b, &mut raw);
                AAudioStreamBuilder_delete(b);
                if raw.is_null() {
                    return None;
                }
                let stream = Self(raw);
                if result != 0
                    || AAudioStream_getFormat(raw) != 1
                    || AAudioStream_getChannelCount(raw) != 2
                    || AAudioStream_getSampleRate(raw) != RATE as i32
                    || AAudioStream_requestStart(raw) != 0
                {
                    return None;
                }
                Some(stream)
            }
        }
        fn write(&self, life: &Life, mut pcm: &[[i16; 2]]) -> bool {
            while !pcm.is_empty() {
                if !life.current() {
                    return false;
                }
                let n = unsafe {
                    AAudioStream_write(self.0, pcm.as_ptr().cast(), pcm.len() as i32, 20_000_000)
                };
                if n <= 0 || n as usize > pcm.len() {
                    return false;
                }
                #[cfg(test)]
                life.written.fetch_add(n as u64, Ordering::Release);
                pcm = &pcm[n as usize..];
            }
            true
        }
    }
    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe {
                AAudioStream_requestStop(self.0);
                AAudioStream_close(self.0);
            }
        }
    }
    fn run(life: &Life, rx: Receiver<Event>) {
        let mut mix = Mixer::default();
        let mut pcm = [[0_i16; 2]; 240];
        let mut stream = None;
        let mut retry = life.origin;
        while life.current() {
            // 无声时阻塞等消息，不持续占有流。旧设备排队过久的音效不在恢复后补播。
            let first = if mix.audible() {
                None
            } else {
                stream = None;
                match rx.recv_timeout(Duration::from_millis(60)) {
                    Ok(event) => Some(event),
                    Err(_) => continue,
                }
            };
            for event in first.into_iter().chain(rx.try_iter()).take(48) {
                if event.time.elapsed() < Duration::from_millis(180) && event.time >= retry {
                    mix.add(event.source, event.dist, event.pan, event.blocked);
                }
            }
            if !mix.audible() || !life.current() {
                continue;
            }
            if stream.is_none() {
                stream = Stream::open();
            }
            mix.fill(&mut pcm);
            if !stream.as_ref().is_some_and(|s| s.write(life, &pcm)) {
                stream = None;
                mix = Mixer::default();
                retry = Instant::now() + Duration::from_millis(350);
            }
        }
        life.stop.store(true, Ordering::Release);
        drop(stream);
        #[cfg(test)]
        life.closed.store(true, Ordering::Release);
    }
    #[cfg(test)]
    #[test]
    #[ignore = "需要 Android 真机及可用的立体声 AAudio 输出"]
    fn device_stereo_write_and_stop() {
        let mut bus = super::GunAudio::default();
        bus.active(true);
        let life = bus.output.as_ref().unwrap().life.clone();
        let timeout = Instant::now() + Duration::from_secs(3);
        while Instant::now() < timeout && life.written.load(Ordering::Acquire) == 0 {
            bus.active(true);
            bus.shot(super::Gun::Mp5, 9., -0.5, false);
            thread::sleep(Duration::from_millis(90));
        }
        assert!(life.written.load(Ordering::Acquire) > 0);
        bus.active(false);
        let timeout = Instant::now() + Duration::from_secs(2);
        while Instant::now() < timeout && !life.closed.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(life.closed.load(Ordering::Acquire));
        assert!(bus.output.is_none());
    }
}
