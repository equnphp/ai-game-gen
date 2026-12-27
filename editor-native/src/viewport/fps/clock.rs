//! FPS 试玩的固定步长时钟。只负责把真实帧间隔折算成 60Hz 整步数，
//! 不感知输入、UI 与渲染；暂停策略由调用方通过显式接口驱动。

/// 单步时长：固定 60Hz，逻辑推进只发生在整步边界上。
const STEP: f64 = 1. / 60.;
/// 单帧计入时钟的真实时长上限；0.1s 恰为 6 步，连续慢帧不积累步数债务。
const MAX_FRAME: f64 = 0.1;
/// 超过该时长的帧视为明显停顿（切后台、卡顿等），整帧丢弃并清空余量。
const SPIKE: f64 = 0.35;
/// 单次 advance 的步数上限，返回值落在 0..=6。
const MAX_STEPS: u32 = 6;

/// 固定步长时钟。默认非暂停、零余量；resume 只在暂停跳变时生效，
/// 并布置下一次可推进的 advance 丢弃暂停间隔。
#[derive(Default)]
pub(in crate::viewport) struct Clock {
    /// 暂停标记：手动 pause 与失焦自动暂停共用；只有显式 resume 能解除。
    paused: bool,
    /// 不足一步的剩余真实时长（余量），跨帧累计、按整步消费。
    remainder: f64,
    /// resume 后武装一次：下一次可推进的 advance 整帧丢弃，避免把暂停间隔算进游戏时间。
    drop_next: bool,
}

impl Clock {
    /// 当前是否处于暂停（含失焦自动暂停）。
    pub(in crate::viewport) fn paused(&self) -> bool {
        self.paused
    }

    /// 暂停。重复调用无副作用；余量原样冻结，等待 resume 时统一清空。
    pub(in crate::viewport) fn pause(&mut self) {
        self.paused = true;
    }

    /// 恢复运行。仅在"暂停 → 运行"跳变时生效：清空余量，并布置下一次 advance 丢弃间隔。
    /// 已在运行时重复调用是空操作：不改余量、不再布置间隔丢弃。
    pub(in crate::viewport) fn resume(&mut self) {
        if self.paused {
            self.paused = false;
            self.remainder = 0.;
            self.drop_next = true;
        }
    }

    /// 把一帧的真实时长 `seconds` 折算成 60Hz 整步数（0..=6）。
    /// `focused=false` 立即自动暂停并保持到显式 resume；`terminal=true` 表示本局冻结。
    pub(in crate::viewport) fn advance(&mut self, seconds: f64, focused: bool, terminal: bool) -> u32 {
        // 失焦自动暂停，只有显式 resume 能解除。
        if !focused {
            self.paused = true;
        }
        // 暂停与冻结帧都不累计、不补偿，余量与间隔标记原样保留。
        if self.paused || terminal {
            return 0;
        }
        // resume 后的第一帧视为跨越暂停的间隔，整帧丢弃。
        if self.drop_next {
            self.drop_next = false;
            return 0;
        }
        // 停顿、非有限或负数帧不可信：整帧丢弃并清空余量，防止追帧雪崩。
        if !seconds.is_finite() || seconds < 0. || seconds > SPIKE {
            self.remainder = 0.;
            return 0;
        }
        // 每帧真实时长上限 0.1s，超出部分不进入时钟。
        self.remainder += seconds.min(MAX_FRAME);
        let steps = ((self.remainder / STEP).floor() as u32).min(MAX_STEPS);
        // 兜底浮点负零头，保证余量永不欠步。
        self.remainder = (self.remainder - steps as f64 * STEP).max(0.);
        steps
    }
}

#[cfg(test)]
mod tests {
    use super::{Clock, STEP};

    #[test]
    fn default_is_running_without_remainder() {
        let mut clock = Clock::default();
        assert!(!clock.paused());
        assert_eq!(clock.advance(0., true, false), 0);
    }

    #[test]
    fn whole_steps_at_60hz() {
        let mut clock = Clock::default();
        assert_eq!(clock.advance(STEP, true, false), 1);
        assert_eq!(clock.advance(STEP, true, false), 1);
        // 余量测试：两个 STEP/2 攒成一个整步。
        assert_eq!(clock.advance(STEP / 2., true, false), 0);
        assert_eq!(clock.advance(STEP / 2., true, false), 1);
        assert_eq!(clock.advance(0.05, true, false), 3);
    }

    #[test]
    fn one_tenth_second_is_exactly_six_steps() {
        let mut clock = Clock::default();
        assert_eq!(clock.advance(0.1, true, false), 6);
        // 0.35s 边界被接受，仍按单帧 0.1s 上限折算。
        assert_eq!(clock.advance(0.35, true, false), 6);
        assert_eq!(clock.advance(0.34, true, false), 6);
    }

    #[test]
    fn spike_invalid_and_negative_frames_are_dropped_with_remainder() {
        let mut clock = Clock::default();
        assert_eq!(clock.advance(STEP / 2., true, false), 0);
        for seconds in [0.36, f64::NAN, f64::INFINITY, -STEP] {
            assert_eq!(clock.advance(seconds, true, false), 0);
            // 余量已清空：再来半步仍不足一整步。
            assert_eq!(clock.advance(0., true, false), 0);
            assert_eq!(clock.advance(STEP / 2., true, false), 0);
        }
        assert_eq!(clock.advance(STEP, true, false), 1);
    }

    #[test]
    fn focus_loss_auto_pauses_until_explicit_resume() {
        let mut clock = Clock::default();
        assert_eq!(clock.advance(STEP, false, false), 0);
        assert!(clock.paused());
        // 焦点恢复也不自动续跑。
        assert_eq!(clock.advance(STEP, true, false), 0);
        assert!(clock.paused());
        clock.resume();
        assert!(!clock.paused());
        // resume 后第一帧丢弃暂停间隔。
        assert_eq!(clock.advance(STEP, true, false), 0);
        assert_eq!(clock.advance(STEP, true, false), 1);
    }

    #[test]
    fn paused_and_terminal_frames_do_not_accumulate() {
        let mut clock = Clock::default();
        clock.pause();
        assert!(clock.paused());
        assert_eq!(clock.advance(0.1, true, false), 0);
        assert_eq!(clock.advance(0.1, true, false), 0);
        clock.resume();
        // resume 清空余量，第一帧间隔被丢弃。
        assert_eq!(clock.advance(STEP, true, false), 0);
        assert_eq!(clock.advance(STEP, true, false), 1);
        for _ in 0..8 {
            assert_eq!(clock.advance(0.02, true, true), 0);
        }
        assert!(!clock.paused());
        // 冻结帧没有累计：零输入帧不推进。
        assert_eq!(clock.advance(0., true, false), 0);
        assert_eq!(clock.advance(0.02, true, false), 1);
    }

    #[test]
    fn repeated_resume_while_running_keeps_remainder() {
        let mut clock = Clock::default();
        assert_eq!(clock.advance(STEP / 2., true, false), 0);
        // 已在运行时 resume 必须是空操作。
        clock.resume();
        assert!(!clock.paused());
        // 半步余量原样保留并凑成整步。
        assert_eq!(clock.advance(STEP / 2., true, false), 1);
    }

    #[test]
    fn resume_after_manual_pause_drops_exactly_one_frame() {
        let mut clock = Clock::default();
        clock.pause();
        clock.resume();
        // 重复 resume 幂等：间隔丢弃只布置一次。
        clock.resume();
        assert_eq!(clock.advance(0.2, true, false), 0);
        assert_eq!(clock.advance(STEP, true, false), 1);
    }

    #[test]
    fn slow_frames_never_accumulate_step_debt() {
        let mut clock = Clock::default();
        for _ in 0..240 {
            assert_eq!(clock.advance(0.1, true, false), 6);
        }
        // 连续慢帧后零输入帧绝不推进。
        assert_eq!(clock.advance(0., true, false), 0);
    }

    #[test]
    fn steps_stay_within_zero_to_six() {
        let mut clock = Clock::default();
        for i in 0..240 {
            let seconds = (i % 13) as f64 * 0.01;
            assert!((0..=6).contains(&clock.advance(seconds, true, false)));
        }
    }
}
