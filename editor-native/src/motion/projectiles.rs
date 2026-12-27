//! 直线弹体与双方真实分段轨迹作相对扫掠。每次发射只消费一次攻击窗口。
use super::movement::Trace;
use super::*;
#[path = "projectile_toi.rs"]
mod toi;

type Traces = BTreeMap<Uuid, Trace>;
type Shots = Vec<(Uuid, StrikeFrame)>;

fn point(p: Point, d: Point, t: f64) -> Point {
    [p[0] + t * d[0], p[1] + t * d[1]]
}

fn first_actor(
    shot: &Projectile,
    d: Point,
    span: f64,
    r: u32,
    traces: &Traces,
) -> Option<(f64, Uuid)> {
    let mut first = None;
    for (&id, trace) in traces {
        if id == shot.actor {
            continue;
        }
        for pair in trace.knots.windows(2) {
            let start = pair[0].0;
            let end = pair[1].0.min(span);
            if start >= end {
                break;
            }
            let Some(local) = toi::circle_entry(
                point(shot.position, d, start),
                point(shot.position, d, end),
                pair[0].1,
                Trace::at(pair, end),
                f64::from(trace.radius + r),
            ) else {
                continue;
            };
            let t = start + local * (end - start);
            // BTreeMap 的实例顺序决定同一时刻的命中者。
            if first.is_none_or(|(old, _)| t < old) {
                first = Some((t, id))
            }
            break;
        }
    }
    first
}

impl Turn {
    fn fire(&mut self, game: &CombatSession, traces: &Traces) -> Result<()> {
        for (&id, f) in &mut self.fighters {
            let Some(a) = f.action.as_mut() else { continue };
            let Some(spec) = game.projectile(a.skill) else {
                continue;
            };
            if a.launched || a.target_lost || a.phase != StrikePhase::Active {
                continue;
            }
            a.launched = true;
            if self.adventure.projectiles.len() >= 128 {
                self.events.push(CombatEvent::ProjectileFull {
                    actor: id,
                    serial: a.serial,
                });
                continue;
            }
            let trace = traces.get(&id).ok_or(INVALID)?;
            self.adventure.projectiles.push(Projectile {
                actor: id,
                action: *a,
                position: trace.knots[0].1,
                remaining_mm: a.reach_mm + trace.radius,
                remaining_ticks: spec.lifetime,
            });
            self.events.push(CombatEvent::Fired {
                actor: id,
                serial: a.serial,
            });
        }
        Ok(())
    }

    pub(super) fn fly(&mut self, game: &CombatSession, traces: &Traces) -> Result<Shots> {
        self.fire(game, traces)?;
        let mut hits = Vec::new();
        for mut shot in std::mem::take(&mut self.adventure.projectiles) {
            let spec = game.projectile(shot.action.skill).ok_or(INVALID)?;
            let p = shot.position;
            let heading = shot.action.heading;
            let distance = spec.speed_mm.min(shot.remaining_mm);
            let span = f64::from(distance) / f64::from(spec.speed_mm);
            let d = [
                heading.sin() * f64::from(spec.speed_mm),
                heading.cos() * f64::from(spec.speed_mm),
            ];
            let end = point(p, d, span);
            let r = spec.radius_mm;
            // 保留发射者的静态碰撞层，角色已移除或更换目标都不影响飞行中的弹体。
            let body = &game.spawn.actors[&shot.actor].body;
            let wall = game
                .crowd
                .sight
                .projectile_hit(p, end, r)
                .into_iter()
                .chain(body.projectile_hit(p, end, r))
                .min_by(f64::total_cmp)
                .map(|t| t * span);
            let actor =
                first_actor(&shot, d, span, r, traces).filter(|(t, _)| wall.is_none_or(|w| *t < w));
            shot.remaining_ticks -= 1;
            shot.remaining_mm -= distance;
            let (time, hit, terrain) = if let Some((t, target)) = actor {
                // 友军实体挡弹但不造成友伤。真实首碰替代瞄准时目标。
                if game.roster[&target].stats.team != game.roster[&shot.actor].stats.team {
                    hits.push((
                        shot.actor,
                        StrikeFrame {
                            target,
                            ..shot.action
                        },
                    ));
                }
                (t, Some(target), false)
            } else if let Some(t) = wall {
                (t, None, true)
            } else if shot.remaining_ticks == 0 || shot.remaining_mm == 0 {
                (span, None, false)
            } else {
                shot.position = end;
                self.adventure.projectiles.push(shot);
                continue;
            };
            self.events.push(CombatEvent::ProjectileEnd {
                actor: shot.actor,
                serial: shot.action.serial,
                position: point(p, d, time),
                hit,
                terrain,
            });
        }
        Ok(hits)
    }
}
