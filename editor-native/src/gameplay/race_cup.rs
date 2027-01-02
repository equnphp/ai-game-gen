//! 三站锦标赛台账，仅由版本化动作重放重建。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CupStatus {
    pub round: u8,
    pub total_points: u16,
    pub rank: usize,
    pub can_next: bool,
    pub finished: bool,
    /// 玩家、三个对手按稳定编号排列。
    pub points: [u16; 4],
}

#[derive(Clone, Debug)]
pub(super) struct Cup {
    pub edge: u16,
    pub driver: u8,
    round: u8,
    complete: bool,
    points: [u16; 4],
    wins: [u8; 4],
}

impl Cup {
    pub(super) fn new(edge: u16, driver: u8) -> Self {
        Self {
            edge,
            driver,
            round: 1,
            complete: false,
            points: [0; 4],
            wins: [0; 4],
        }
    }

    pub(super) fn grip_percent(&self) -> u32 {
        [100, 90, 80][usize::from(self.round - 1)]
    }

    pub(super) fn status(&self) -> CupStatus {
        // 同分比较分站冠军次数，再按固定车手编号决胜。
        let rank = 1
            + (1..4)
                .filter(|&i| (self.points[i], self.wins[i]) > (self.points[0], self.wins[0]))
                .count();
        CupStatus {
            round: self.round,
            total_points: self.points[0],
            rank,
            can_next: self.complete && self.round < 3,
            finished: self.complete && self.round == 3,
            points: self.points,
        }
    }

    pub(super) fn settle(&mut self, order: [usize; 4]) {
        if self.complete {
            return;
        }
        for (place, car) in order.into_iter().enumerate() {
            self.points[car] += [10, 6, 4, 2][place];
            if place == 0 {
                self.wins[car] += 1;
            }
        }
        self.complete = true;
    }

    pub(super) fn next(&mut self) -> bool {
        if !self.status().can_next {
            return false;
        }
        self.round += 1;
        self.complete = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoring_is_once_only_and_three_rounds_are_bounded() {
        let mut cup = Cup::new(0, 1);
        assert!(!cup.next());
        cup.settle([0, 1, 2, 3]);
        cup.settle([3, 2, 1, 0]);
        assert_eq!((cup.status().total_points, cup.status().rank), (10, 1));
        assert!(cup.next());
        cup.settle([1, 0, 2, 3]);
        assert!(cup.next());
        cup.settle([2, 0, 1, 3]);
        assert!(cup.status().finished);
        assert!(!cup.next());
        assert_eq!(cup.status().points, [22, 20, 18, 6]);
    }
}
