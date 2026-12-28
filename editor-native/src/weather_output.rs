//! Android 天气声仅在后台使用 AAudio；界面线程只覆盖最新目标，不等待音频设备。
#![cfg(target_os = "android")]

use crate::{weather_sound::Mix, weather_synth::Synth};
use std::{
    ffi::c_void,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const RATE: i32 = 48_000;
const FRAMES: usize = 480;
const TIMEOUT_NS: i64 = 20_000_000;

// API 26 上的非回调输出接口；只允许后台线程拥有并关闭流。
#[link(name = "aaudio")]
unsafe extern "C" {
    fn AAudio_createStreamBuilder(builder: *mut *mut c_void) -> i32;
    fn AAudioStreamBuilder_delete(builder: *mut c_void) -> i32;
    fn AAudioStreamBuilder_setDirection(builder: *mut c_void, direction: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut c_void, format: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut c_void, channels: i32);
    fn AAudioStreamBuilder_setSampleRate(builder: *mut c_void, rate: i32);
    fn AAudioStreamBuilder_setSharingMode(builder: *mut c_void, mode: i32);
    fn AAudioStreamBuilder_openStream(builder: *mut c_void, stream: *mut *mut c_void) -> i32;
    fn AAudioStream_requestStart(stream: *mut c_void) -> i32;
    fn AAudioStream_requestStop(stream: *mut c_void) -> i32;
    fn AAudioStream_getSampleRate(stream: *mut c_void) -> i32;
    fn AAudioStream_getChannelCount(stream: *mut c_void) -> i32;
    fn AAudioStream_getFormat(stream: *mut c_void) -> i32;
    fn AAudioStream_write(
        stream: *mut c_void,
        buffer: *const c_void,
        frames: i32,
        timeout: i64,
    ) -> i32;
    fn AAudioStream_close(stream: *mut c_void) -> i32;
}

struct Shared {
    sequence: AtomicU64,
    mix: AtomicU64,
    gain: AtomicU64,
    thunder: AtomicU64,
    epoch: AtomicU64,
    android_epoch: AtomicU64,
    last_frame_ms: AtomicU64,
    origin: Instant,
    quit: AtomicBool,
    #[cfg(test)]
    written: AtomicU64,
    #[cfg(test)]
    closed: AtomicU64,
    #[cfg(test)]
    opened: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            mix: AtomicU64::new(0),
            gain: AtomicU64::new(0),
            thunder: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            android_epoch: AtomicU64::new(crate::android_entry::pause_epoch()),
            last_frame_ms: AtomicU64::new(0),
            origin: Instant::now(),
            quit: AtomicBool::new(false),
            #[cfg(test)]
            written: AtomicU64::new(0),
            #[cfg(test)]
            closed: AtomicU64::new(0),
            #[cfg(test)]
            opened: AtomicBool::new(false),
        }
    }
}

fn level(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        0.
    }
}

fn pack(rain: f32, wind: f32) -> u64 {
    u64::from(level(rain).to_bits()) | (u64::from(level(wind).to_bits()) << 32)
}

fn unpack(value: u64) -> (f32, f32) {
    (
        f32::from_bits(value as u32),
        f32::from_bits((value >> 32) as u32),
    )
}

pub(crate) struct Output {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    last_thunder: u64,
}

impl Default for Output {
    fn default() -> Self {
        let shared = Arc::new(Shared::default());
        let target = shared.clone();
        // 创建失败直接静音；不在每次 set 时反复申请线程或设备。
        let worker = thread::Builder::new()
            .name("gamegen-weather-audio".into())
            .spawn(move || run(target))
            .ok();
        Self {
            shared,
            worker,
            last_thunder: 0,
        }
    }
}

impl Output {
    pub(crate) fn set(&mut self, mix: Mix) {
        self.shared.sequence.fetch_add(1, Ordering::AcqRel);
        let gain = level(mix.gain);
        self.shared
            .mix
            .store(pack(mix.rain, mix.wind), Ordering::Release);
        self.shared
            .gain
            .store(u64::from(gain.to_bits()), Ordering::Release);
        self.shared
            .android_epoch
            .store(crate::android_entry::pause_epoch(), Ordering::Release);
        self.shared
            .last_frame_ms
            .store(elapsed_ms(&self.shared), Ordering::Release);
        if mix.thunder == 0 {
            // 过区或时间线重置时撤销未消费的雷声，让已发出的尾音自然衰减。
            self.shared.thunder.store(0, Ordering::Release);
        } else if mix.thunder != self.last_thunder {
            self.last_thunder = mix.thunder;
            // 单槽合并：新的雷声覆盖尚未消费的旧事件，避免队列积压。
            if gain > 0. {
                self.shared.thunder.store(mix.thunder, Ordering::Release);
            }
        }
        if gain == 0. {
            // 静音时丢弃雷声并撤销在途缓冲，不在再次开启音量后补播。
            self.shared.thunder.store(0, Ordering::Release);
            self.shared.epoch.fetch_add(1, Ordering::AcqRel);
        }
        self.shared.sequence.fetch_add(1, Ordering::Release);
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }

    pub(crate) fn stop(&mut self) {
        self.shared.sequence.fetch_add(1, Ordering::AcqRel);
        self.shared.mix.store(0, Ordering::Release);
        self.shared.gain.store(0, Ordering::Release);
        self.shared.thunder.store(0, Ordering::Release);
        self.shared.epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.sequence.fetch_add(1, Ordering::Release);
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop();
        self.shared.quit.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            // 不在渲染线程等待驱动；后台在有界写入返回后关闭流并退出。
            worker.thread().unpark();
        }
    }
}

fn elapsed_ms(shared: &Shared) -> u64 {
    shared
        .origin
        .elapsed()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

struct Snapshot {
    mix: u64,
    gain: f32,
    thunder: u64,
    epoch: u64,
    android_epoch: u64,
    frame_ms: u64,
}
fn snapshot(shared: &Shared) -> Option<Snapshot> {
    // UI 线程是唯一写入者；读到写入中的帧时本轮直接跳过。
    let before = shared.sequence.load(Ordering::Acquire);
    if before & 1 != 0 {
        return None;
    }
    let row = Snapshot {
        mix: shared.mix.load(Ordering::Acquire),
        gain: f32::from_bits(shared.gain.load(Ordering::Acquire) as u32),
        thunder: shared.thunder.load(Ordering::Acquire),
        epoch: shared.epoch.load(Ordering::Acquire),
        android_epoch: shared.android_epoch.load(Ordering::Acquire),
        frame_ms: shared.last_frame_ms.load(Ordering::Acquire),
    };
    (shared.sequence.load(Ordering::Acquire) == before).then_some(row)
}

fn valid(shared: &Shared, row: &Snapshot) -> bool {
    row.gain > 0.
        && row.android_epoch == crate::android_entry::pause_epoch()
        && elapsed_ms(shared).saturating_sub(row.frame_ms) <= 1000
}

struct Stream {
    raw: *mut c_void,
    shared: Arc<Shared>,
}
impl Stream {
    fn open(shared: &Arc<Shared>) -> Option<Self> {
        let mut builder = ptr::null_mut();
        // Builder 与 Stream 都只在此 worker 内访问；失败时清理已创建资源。
        unsafe {
            if AAudio_createStreamBuilder(&mut builder) != 0 || builder.is_null() {
                return None;
            }
            AAudioStreamBuilder_setDirection(builder, 0); // AAUDIO_DIRECTION_OUTPUT
            AAudioStreamBuilder_setFormat(builder, 1); // AAUDIO_FORMAT_PCM_I16
            AAudioStreamBuilder_setChannelCount(builder, 1);
            AAudioStreamBuilder_setSampleRate(builder, RATE);
            AAudioStreamBuilder_setSharingMode(builder, 1); // AAUDIO_SHARING_MODE_SHARED
            let mut stream = ptr::null_mut();
            let result = AAudioStreamBuilder_openStream(builder, &mut stream);
            AAudioStreamBuilder_delete(builder);
            if result != 0 || stream.is_null() {
                if !stream.is_null() {
                    AAudioStream_close(stream);
                }
                return None;
            }
            let stream = Self {
                raw: stream,
                shared: shared.clone(),
            };
            // 实际协商结果不符时静音，不能用错误采样格式解释缓冲区。
            if AAudioStream_getSampleRate(stream.raw) != RATE
                || AAudioStream_getChannelCount(stream.raw) != 1
                || AAudioStream_getFormat(stream.raw) != 1
            {
                return None;
            }
            if AAudioStream_requestStart(stream.raw) != 0 {
                return None;
            }
            #[cfg(test)]
            stream.shared.opened.store(true, Ordering::Release);
            Some(stream)
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            AAudioStream_requestStop(self.raw);
            let closed = AAudioStream_close(self.raw);
            #[cfg(test)]
            if closed == 0 {
                self.shared.opened.store(false, Ordering::Release);
                self.shared.closed.fetch_add(1, Ordering::AcqRel);
            }
            #[cfg(not(test))]
            let _ = closed;
        }
    }
}

fn run(shared: Arc<Shared>) {
    let mut stream: Option<Stream> = None;
    let mut synth = Synth::default();
    let mut epoch = shared.epoch.load(Ordering::Acquire);
    let mut failed = false;
    let mut last_event = 0;
    let mut thunder_signal = 0;
    let mut tail: Option<Instant> = None;
    let mut live = false;
    let mut pcm = [0_i16; FRAMES];
    loop {
        if shared.quit.load(Ordering::Acquire) {
            break;
        }
        let Some(row) = snapshot(&shared) else {
            thread::yield_now();
            continue;
        };
        if row.epoch != epoch {
            stream = None;
            synth = Synth::default();
            tail = None;
            thunder_signal = 0;
            failed = false;
            live = false;
            epoch = row.epoch;
        }
        // 生命周期代次改变或超过一秒没有渲染帧，均撤销旧音量和雷声。
        if !valid(&shared, &row) {
            stream = None;
            if row.thunder != 0 {
                last_event = row.thunder;
            }
            if live {
                synth = Synth::default();
                tail = None;
                thunder_signal = 0;
                live = false;
            }
            thread::park_timeout(Duration::from_millis(50));
            continue;
        }
        live = true;
        let (rain, wind) = unpack(row.mix);
        let event = row.thunder;
        if event != 0 && event != last_event {
            last_event = event;
            thunder_signal = event;
            tail = Some(Instant::now() + Duration::from_secs(5));
        }
        // 突然转晴时留出衰减窗口，避免截断上一块 PCM。
        if rain > 0. || wind > 0. {
            let fade = Instant::now() + Duration::from_millis(350);
            tail = Some(tail.map_or(fade, |end| end.max(fade)));
        }
        let audible = tail.is_some_and(|end| Instant::now() < end);
        if !audible || failed {
            stream = None;
            // 唤醒也可能先于 park；unpark 的单个许可可保留，不丢最新状态。
            thread::park_timeout(Duration::from_millis(100));
            continue;
        }
        if stream.is_none() {
            if snapshot(&shared).is_none_or(|now| now.epoch != epoch || !valid(&shared, &now)) {
                continue;
            }
            stream = Stream::open(&shared);
            if stream.is_none() {
                failed = true;
                continue;
            }
            // 打开设备期间可能切后台；这种交错不能进入合成或写入。
            if snapshot(&shared).is_none_or(|now| now.epoch != epoch || !valid(&shared, &now)) {
                stream = None;
                continue;
            }
        }
        synth.fill(
            &mut pcm,
            Mix {
                rain,
                wind,
                thunder: thunder_signal,
                gain: row.gain,
            },
        );
        let mut sent = 0;
        while sent < pcm.len() {
            let current = snapshot(&shared);
            if shared.quit.load(Ordering::Acquire)
                || current
                    .as_ref()
                    .is_none_or(|now| now.epoch != epoch || !valid(&shared, now))
            {
                break;
            }
            let written = unsafe {
                AAudioStream_write(
                    stream.as_ref().unwrap().raw,
                    pcm[sent..].as_ptr().cast(),
                    (pcm.len() - sent) as i32,
                    TIMEOUT_NS,
                )
            };
            if written < 0 || written as usize > pcm.len() - sent {
                failed = true;
                stream = None;
                break;
            }
            if written == 0 {
                break;
            }
            #[cfg(test)]
            shared.written.fetch_add(written as u64, Ordering::AcqRel);
            sent += written as usize;
        }
    }
    drop(stream);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "需要 Android 真机与可用 AAudio 输出设备"]
    fn device_writes_pcm_and_stop_closes_stream() {
        let mut output = Output::default();
        let mix = Mix {
            rain: 0.08,
            wind: 0.08,
            gain: 0.08,
            thunder: 0,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && output.shared.written.load(Ordering::Acquire) == 0 {
            output.set(mix);
            thread::sleep(Duration::from_millis(30));
        }
        assert!(
            output.shared.written.load(Ordering::Acquire) > 0,
            "AAudio 未确认写入帧"
        );
        assert!(output.shared.opened.load(Ordering::Acquire));
        let before = output.shared.closed.load(Ordering::Acquire);
        output.stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && output.shared.closed.load(Ordering::Acquire) == before {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            output.shared.closed.load(Ordering::Acquire) > before,
            "AAudio 未确认关闭"
        );
        assert!(!output.shared.opened.load(Ordering::Acquire));
    }
}
