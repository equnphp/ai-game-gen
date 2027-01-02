//! 只按 60 Hz 战斗步处理手雷。躲避由可感知的实体触发，不预读弹道或玩家输入。
use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Policy {
    Patrol,
    SquadV2,
    MixedV3,
}

impl Battle {
    pub(super) fn escapes(&self, eye: V, tick: u64, frags: &Frags) -> Vec<Option<V>> {
        if self.policy == Policy::Patrol || self.mission.is_some() || !frags.active() {
            return Vec::new();
        }
        let mut chosen = Vec::with_capacity(self.bots.len());
        for (i, bot) in self.bots.iter().enumerate() {
            let p = bot.at;
            if bot.hp == 0
                || bot.locomotion.toss.is_some()
                || tick < bot.hurt && bot.reaction.is_some_and(|r| r.zone == sentinel::Zone::Head)
            {
                chosen.push(None);
                continue;
            }
            let chest = math::add(p, [0., 1.15, 0.]);
            let risks: Vec<_> = frags.dangers(chest, tick).collect();
            if risks.is_empty() {
                chosen.push(None);
                continue;
            }
            // 多个爆点取最坏余量，引信越短权重越高。候选只看局部一步，
            // 与队友本步已选终点、前帧位置均保持间隔，最后仍调用原碰撞扫掠。
            let margin = |q: V| {
                risks
                    .iter()
                    .map(|&(center, remaining)| {
                        let d = math::length(math::sub(math::add(q, [0., 1.15, 0.]), center));
                        d - BLAST_RADIUS + remaining as f32 * 0.018
                    })
                    .fold(f32::INFINITY, f32::min)
            };
            let mut best = p;
            let mut best_margin = margin(p);
            let stride = (2.7 / 60.) * if tick < bot.limp_until { 0.34 } else { 1. };
            let overlap = overlaps_player(
                eye[1] - self.player_size[1] * EYE_RATIO,
                self.player_size[1],
            );
            let contact = (self.player_size[0] + SENTINEL_RADIUS).max(1.1);
            let away = |at: V| (at[0] - eye[0]).hypot(at[2] - eye[2]);
            for j in 0..8 {
                let (dx, dz) = [
                    (1., 0.),
                    (0., 1.),
                    (-1., 0.),
                    (0., -1.),
                    (0.70710677, 0.70710677),
                    (-0.70710677, 0.70710677),
                    (-0.70710677, -0.70710677),
                    (0.70710677, -0.70710677),
                ][(j + i) % 8];
                let q = math::add(p, [stride * dx, 0., stride * dz]);
                let score = margin(q);
                if score <= best_margin
                    || (overlap && away(q) < contact && away(q) <= away(p))
                    || !self.free(p, q, i)
                    || chosen
                        .iter()
                        .flatten()
                        .any(|&other| math::length(math::sub(other, q)) < 0.94)
                {
                    continue;
                }
                best_margin = score;
                best = q;
            }
            // 被围住时宁可原地停火，不能穿过队友、墙角或借原有追击继续接近爆点。
            chosen.push(Some(best));
        }
        chosen
    }
}
