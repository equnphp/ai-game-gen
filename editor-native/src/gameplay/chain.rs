//! 有序任务只消费当前步骤的真实事件；调用方负责计划校验与固定步事务。

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Goal {
    Kill,
    Collect,
    Deliver,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub chapter: u16,
    pub goal: Goal,
    pub count: u16,
    pub xp: u16,
}

impl Goal {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Kill => "kill",
            Self::Collect => "collect",
            Self::Deliver => "deliver",
            Self::Clear => "clear",
        }
    }
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct Progress {
    done: usize,
    count: u16,
    cargo: u16,
    xp: u16,
    // 每幕守卫和信件使用固定身份，防止失败重试与回访重复领用。
    kills: [u8; 24],
    letters: [u8; 28],
}

impl Progress {
    pub fn done(&self) -> usize {
        self.done
    }
    pub fn count(&self) -> u16 {
        self.count
    }
    pub fn cargo(&self) -> u16 {
        self.cargo
    }
    pub fn xp(&self) -> u16 {
        self.xp
    }

    fn active<'a>(&self, steps: &'a [Step], scene: u16) -> Option<&'a Step> {
        if scene >= 32 {
            return None;
        }
        let step = steps.get(self.done)?;
        (step.chapter == scene + 1 && step.count > 0 && (1..=500).contains(&step.xp))
            .then_some(step)
    }

    fn finish(&mut self, step: &Step) {
        self.done += 1;
        self.count = 0;
        // 合法计划最多 16 步，每步至多 500；饱和操作也避免无效输入导致溢出。
        self.xp = self.xp.saturating_add(step.xp);
    }

    /// 只在当前击倒步骤记录真实守卫，未来步骤不能提前累计。
    pub fn kill(&mut self, steps: &[Step], scene: u16, index: u16) {
        let Some(step) = self.active(steps, scene) else {
            return;
        };
        if step.goal != Goal::Kill || index >= 6 {
            return;
        }
        let bit = usize::from(scene) * 6 + usize::from(index);
        let mask = 1u8 << (bit % 8);
        if self.kills[bit / 8] & mask != 0 {
            return;
        }
        self.kills[bit / 8] |= mask;
        self.count = self.count.saturating_add(1);
        if self.count >= step.count {
            self.finish(step);
        }
    }

    /// 收信进度和货物只在当前收集步骤中接受真实信件身份。
    pub fn letter(&mut self, steps: &[Step], scene: u16, index: u16) {
        let Some(step) = self.active(steps, scene) else {
            return;
        };
        if step.goal != Goal::Collect || index >= 7 {
            return;
        }
        let bit = usize::from(scene) * 7 + usize::from(index);
        let mask = 1u8 << (bit % 8);
        if self.letters[bit / 8] & mask != 0 {
            return;
        }
        self.letters[bit / 8] |= mask;
        self.count = self.count.saturating_add(1);
        self.cargo = self.cargo.saturating_add(1);
        if self.count >= step.count {
            self.finish(step);
        }
    }

    /// 收集和击倒未完成时阻止本幕出口；交付须持有足量真实货物。
    pub fn can_exit(&self, steps: &[Step], scene: u16) -> bool {
        if scene >= 32 {
            return false;
        }
        let Some(step) = steps.get(self.done) else {
            return true;
        };
        if step.chapter != scene + 1 {
            return step.chapter > scene + 1;
        }
        if step.count == 0 || !(1..=500).contains(&step.xp) {
            return false;
        }
        match step.goal {
            Goal::Kill | Goal::Collect => false,
            Goal::Deliver => self.cargo >= step.count,
            Goal::Clear => step.count == 1,
        }
    }

    /// 调用方只在真实出口动作成功的候选帧调用，失败不得结算。
    pub fn exit(&mut self, steps: &[Step], scene: u16) -> bool {
        if !self.can_exit(steps, scene) {
            return false;
        }
        if let Some(step) = self.active(steps, scene) {
            match step.goal {
                Goal::Deliver => {
                    self.cargo -= step.count;
                    self.finish(step);
                }
                Goal::Clear => self.finish(step),
                Goal::Kill | Goal::Collect => return false,
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(chapter: u16, goal: Goal, count: u16, xp: u16) -> Step {
        Step {
            chapter,
            goal,
            count,
            xp,
        }
    }
    fn bytes(p: &Progress) -> Vec<u8> {
        serde_json::to_vec(p).unwrap()
    }

    #[test]
    fn wire_names_and_closed_steps() {
        let s = step(1, Goal::Kill, 2, 10);
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"chapter":1,"goal":"kill","count":2,"xp":10}"#
        );
        assert_eq!(
            serde_json::from_str::<Step>(&serde_json::to_string(&s).unwrap()).unwrap(),
            s
        );
        assert!(
            serde_json::from_str::<Step>(
                r#"{"chapter":1,"goal":"kill","count":2,"xp":10,"extra":0}"#
            )
            .is_err()
        );
        assert!(serde_json::from_str::<Goal>(r#""Kill""#).is_err());
    }

    #[test]
    fn ordered_events_no_future_credit_and_stable_identity() {
        let steps = [
            step(1, Goal::Kill, 2, 20),
            step(2, Goal::Collect, 1, 30),
            step(2, Goal::Deliver, 1, 40),
        ];
        let mut p = Progress::default();
        let initial = bytes(&p);
        p.letter(&steps, 1, 0);
        p.kill(&steps, 32, 0);
        p.kill(&steps, 0, 6);
        assert_eq!(bytes(&p), initial);
        assert!(!p.can_exit(&steps, 0));
        assert!(!p.exit(&steps, 0));
        p.kill(&steps, 0, 0);
        let once = bytes(&p);
        p.kill(&steps, 0, 0);
        assert_eq!(bytes(&p), once);
        p.kill(&steps, 0, 1);
        assert_eq!((p.done(), p.count(), p.xp()), (1, 0, 20));
        assert!(p.exit(&steps, 0));
        assert!(!p.can_exit(&steps, 1));
        p.letter(&steps, 1, 0);
        assert_eq!((p.done(), p.cargo(), p.xp()), (2, 1, 50));
        assert!(p.exit(&steps, 1));
        assert_eq!((p.done(), p.cargo(), p.xp()), (3, 0, 90));
        let complete = bytes(&p);
        assert!(p.exit(&steps, 1));
        assert_eq!(bytes(&p), complete);
    }

    #[test]
    fn deliver_never_overdraws_and_clear_requires_one() {
        let mut p = Progress::default();
        let deliver = [step(1, Goal::Deliver, 1, 10)];
        let initial = bytes(&p);
        assert!(!p.can_exit(&deliver, 0));
        assert!(!p.exit(&deliver, 0));
        assert_eq!(bytes(&p), initial);
        let invalid = [step(1, Goal::Clear, 2, 10)];
        assert!(!p.exit(&invalid, 0));
        assert_eq!(bytes(&p), initial);
        let clear = [step(1, Goal::Clear, 1, 10)];
        assert!(!p.exit(&clear, 32));
        assert!(p.exit(&clear, 0));
        assert_eq!((p.done(), p.xp()), (1, 10));
    }

    #[test]
    fn same_scene_collect_then_deliver_and_cross_scene_identity() {
        let steps = [
            step(1, Goal::Collect, 1, 1),
            step(1, Goal::Deliver, 1, 2),
            step(2, Goal::Collect, 1, 3),
            step(2, Goal::Clear, 1, 4),
        ];
        let mut p = Progress::default();
        p.letter(&steps, 0, 6);
        assert!(p.exit(&steps, 0));
        p.letter(&steps, 1, 6);
        assert_eq!((p.done(), p.cargo(), p.xp()), (3, 1, 6));
        assert!(p.exit(&steps, 1));
        assert_eq!((p.done(), p.cargo(), p.xp()), (4, 1, 10));
    }
}
