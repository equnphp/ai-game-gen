//! 按关卡容量检查任务顺序与信件交付，不修改运行进度。
use super::chain::{Goal, Step};

/// 容量按作者关号或编译后的幕号从一开始排列，调用方不得混用两种口径。
pub(super) fn validate(steps: &[Step], capacity: &[(u16, u16)]) -> bool {
    if !(2..=16).contains(&steps.len()) || capacity.is_empty() || capacity.len() > 32 {
        return false;
    }

    let mut previous_chapter = 0u16;
    let mut previous_is_primary = false;
    let mut group_len = 0u8;
    let mut available_letters = 0u16;

    for step in steps {
        let chapter = usize::from(step.chapter);
        if chapter == 0
            || chapter > capacity.len()
            || step.chapter < previous_chapter
            || step.count == 0
            || !(1..=500).contains(&step.xp)
        {
            return false;
        }

        if step.chapter != previous_chapter {
            group_len = 0;
        }
        group_len += 1;
        if group_len > 2
            || (group_len == 2
                && (!previous_is_primary || !matches!(&step.goal, Goal::Deliver | Goal::Clear)))
        {
            return false;
        }

        let (kills, letters) = capacity[chapter - 1];
        match &step.goal {
            Goal::Kill if step.count <= kills.min(6) => {}
            // 只有完成的收集目标计入任务信件，其他收集和剩余容量不可交付。
            Goal::Collect if step.count <= letters.min(7) => {
                available_letters += step.count;
            }
            Goal::Deliver if step.count <= available_letters => {
                available_letters -= step.count;
            }
            Goal::Clear if step.count == 1 => {}
            _ => return false,
        }
        previous_is_primary = matches!(&step.goal, Goal::Kill | Goal::Collect);
        previous_chapter = step.chapter;
    }
    true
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

    #[test]
    fn valid_pairs_and_skipped_chapters() {
        let caps = [(6, 2), (0, 3), (6, 7), (0, 0)];
        assert!(validate(
            &[step(1, Goal::Kill, 6, 1), step(1, Goal::Clear, 1, 500)],
            &caps
        ));
        assert!(validate(
            &[step(1, Goal::Collect, 2, 1), step(1, Goal::Deliver, 2, 1)],
            &caps
        ));
        assert!(validate(
            &[step(1, Goal::Collect, 2, 1), step(3, Goal::Deliver, 2, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Kill, 1, 1), step(3, Goal::Deliver, 1, 1)],
            &caps
        ));
        assert!(validate(
            &[step(1, Goal::Clear, 1, 1), step(4, Goal::Clear, 1, 1)],
            &caps
        ));
    }

    #[test]
    fn step_count_capacity_and_chapter_boundaries() {
        let caps = [(1, 1); 32];
        assert!(!validate(&[], &caps));
        assert!(!validate(&[step(1, Goal::Clear, 1, 1)], &caps));
        let sixteen: Vec<_> = (1..=16).map(|c| step(c, Goal::Clear, 1, 1)).collect();
        let seventeen: Vec<_> = (1..=17).map(|c| step(c, Goal::Clear, 1, 1)).collect();
        assert!(validate(&sixteen, &caps));
        assert!(!validate(&seventeen, &caps));
        assert!(!validate(&sixteen, &[]));
        assert!(!validate(&sixteen, &[(1, 1); 33]));
        assert!(validate(
            &[step(1, Goal::Clear, 1, 1), step(32, Goal::Clear, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(0, Goal::Clear, 1, 1), step(1, Goal::Clear, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Clear, 1, 1), step(33, Goal::Clear, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(2, Goal::Clear, 1, 1), step(1, Goal::Clear, 1, 1)],
            &caps
        ));
    }

    #[test]
    fn each_group_allows_only_primary_then_terminal() {
        let caps = [(6, 7), (6, 7)];
        assert!(validate(
            &[
                step(1, Goal::Collect, 1, 1),
                step(2, Goal::Kill, 1, 1),
                step(2, Goal::Deliver, 1, 1)
            ],
            &caps
        ));
        assert!(validate(
            &[step(1, Goal::Collect, 1, 1), step(1, Goal::Clear, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Kill, 1, 1), step(1, Goal::Collect, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[
                step(1, Goal::Collect, 1, 1),
                step(2, Goal::Deliver, 1, 1),
                step(2, Goal::Clear, 1, 1)
            ],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Clear, 1, 1), step(1, Goal::Kill, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[
                step(1, Goal::Kill, 1, 1),
                step(1, Goal::Clear, 1, 1),
                step(1, Goal::Deliver, 1, 1)
            ],
            &caps
        ));
    }

    #[test]
    fn nonzero_counts_reward_limits_and_identity_limits() {
        let caps = [(u16::MAX, u16::MAX), (2, 3)];
        assert!(validate(
            &[step(1, Goal::Kill, 6, 500), step(2, Goal::Collect, 3, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Kill, 7, 1), step(2, Goal::Clear, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Collect, 8, 1), step(2, Goal::Clear, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Clear, 1, 1), step(2, Goal::Kill, 3, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Clear, 1, 1), step(2, Goal::Collect, 4, 1)],
            &caps
        ));
        for (count, xp) in [(0, 1), (1, 0), (1, 501), (2, 1)] {
            assert!(!validate(
                &[step(1, Goal::Clear, count, xp), step(2, Goal::Clear, 1, 1)],
                &caps
            ));
        }
        assert!(!validate(
            &[step(1, Goal::Deliver, 0, 1), step(2, Goal::Clear, 1, 1)],
            &caps
        ));
    }

    #[test]
    fn deliveries_cannot_use_future_or_reuse_consumed_letters() {
        let caps = [(0, 2), (0, 0), (0, 3)];
        // 本关有额外信件、跳过的关有容量，都不能充当已完成的收集目标。
        assert!(!validate(
            &[step(1, Goal::Collect, 1, 1), step(1, Goal::Deliver, 2, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Clear, 1, 1), step(3, Goal::Deliver, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[step(1, Goal::Clear, 1, 1), step(3, Goal::Deliver, 1, 1)],
            &[(0, 0), (0, 7), (0, 0)]
        ));
        assert!(!validate(
            &[step(1, Goal::Deliver, 1, 1), step(3, Goal::Collect, 1, 1)],
            &caps
        ));
        assert!(!validate(
            &[
                step(1, Goal::Collect, 2, 1),
                step(1, Goal::Deliver, 2, 1),
                step(2, Goal::Deliver, 1, 1)
            ],
            &caps
        ));
        assert!(validate(
            &[
                step(1, Goal::Collect, 2, 1),
                step(1, Goal::Deliver, 2, 1),
                step(3, Goal::Collect, 3, 1),
                step(3, Goal::Deliver, 3, 1)
            ],
            &caps
        ));
        assert!(!validate(
            &[
                step(1, Goal::Collect, 2, 1),
                step(1, Goal::Deliver, 2, 1),
                step(3, Goal::Collect, 3, 1),
                step(3, Goal::Deliver, 4, 1)
            ],
            &caps
        ));
        assert!(validate(
            &[
                step(1, Goal::Collect, 2, 1),
                step(3, Goal::Collect, 3, 1),
                step(3, Goal::Deliver, 5, 1)
            ],
            &caps
        ));
    }
}
