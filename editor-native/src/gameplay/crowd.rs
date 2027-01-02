//! 已提交世界时钟的只读人群投影；不产生物理实体、交互或存档字段。
use super::super::{
    Frame, Rules, Session, platform,
    population::{Population, Visitor},
};

const LIMIT: usize = 6;
const MARGIN: i64 = 150;
const HEIGHT: i64 = 550;
const HANDOFF: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bystander {
    pub home: u16,
    pub slot: u16,
    /// 脚底世界坐标，毫米；x 向右，y 向上，z 为纵深。
    pub foot: [i32; 3],
    /// 沿 x 的朝向，-1 向左、1 向右。
    pub facing: i8,
    /// 群体日程阶段，沿用 Population 的 0、1、2。
    pub phase: u8,
    /// 1 表示进入本区的交接过程，-1 表示即将离开，0 为本区常态。
    pub transition: i8,
    /// 交接淡入淡出透明度，常态为 255。
    pub opacity: u8,
}

// 在静止出生台选连续净空；对其他平台取整个运动包围盒，宁可不绘制也不穿墙。
fn corridor(r: &platform::Rules, z: i64) -> Option<(i64, i64, i64)> {
    let floor = r.blocks.first()?;
    if floor.kind != platform::Kind::Solid || floor.travel != [0; 3] {
        return None;
    }
    let y = i64::from(floor.max[1]);
    if y <= i64::from(r.kill_y)
        || z < i64::from(floor.min[2]) + MARGIN
        || z > i64::from(floor.max[2]) - MARGIN
    {
        return None;
    }
    let lo = i64::from(floor.min[0]) + MARGIN;
    let hi = i64::from(floor.max[0]) - MARGIN;
    if lo >= hi {
        return None;
    }
    let mut free = vec![(lo, hi)];
    for block in r.blocks.iter().skip(1) {
        let low = |axis: usize| i64::from(block.min[axis]) + i64::from(block.travel[axis].min(0));
        let high = |axis: usize| i64::from(block.max[axis]) + i64::from(block.travel[axis].max(0));
        if low(1) >= y + HEIGHT || high(1) <= y || low(2) >= z + MARGIN || high(2) <= z - MARGIN {
            continue;
        }
        let left = low(0) - MARGIN;
        let right = high(0) + MARGIN;
        let mut next = Vec::new();
        for (a, b) in free {
            if right <= a || left >= b {
                next.push((a, b));
                continue;
            }
            if left > a {
                next.push((a, left.min(b)));
            }
            if right < b {
                next.push((right.max(a), b));
            }
        }
        free = next;
        if free.is_empty() {
            return None;
        }
    }
    free.into_iter()
        .filter(|(a, b)| b - a >= 100)
        .max_by_key(|(a, b)| (b - a, -*a))
        .map(|(a, b)| (a, b, y))
}

// 日程在交接窗口内最多切换一次；二分只读取同一身份的既有定位。
fn first_change(
    pop: &Population,
    v: Visitor,
    mut left: u64,
    mut right: u64,
    destination: u16,
) -> u64 {
    while left < right {
        let mid = left + (right - left) / 2;
        if pop
            .locate(v.home, v.slot, mid)
            .is_some_and(|p| p.region == destination)
        {
            right = mid;
        } else {
            left = mid + 1;
        }
    }
    left
}

fn position(pop: &Population, v: Visitor, tick: u64, lo: i64, hi: i64) -> (i64, i8, i8, u8) {
    let phase = (tick % 480 + u64::from(v.home) * 67 + u64::from(v.slot) * 43) % 480;
    let forward = phase < 240;
    let n = (if forward { phase } else { 480 - phase }) as i64;
    let normal = lo + (hi - lo) * n / 240;
    let past = tick.saturating_sub(HANDOFF);
    if let Some(previous) = pop
        .locate(v.home, v.slot, past)
        .filter(|p| p.region != v.region)
    {
        let start = first_change(pop, v, past, tick, v.region);
        let age = tick - start;
        let (edge, facing) = if previous.region < v.region {
            (lo, 1)
        } else {
            (hi, -1)
        };
        // 使用同一真实交接时长计算坐标和透明度，避免依赖渲染帧率。
        return (
            edge + (normal - edge) * age as i64 / HANDOFF as i64,
            facing,
            1,
            (age * 255 / HANDOFF) as u8,
        );
    }
    if let Some(future_tick) = tick.checked_add(HANDOFF)
        && let Some(next) = pop
            .locate(v.home, v.slot, future_tick)
            .filter(|p| p.region != v.region)
    {
        let end = first_change(pop, v, tick, future_tick, next.region);
        let remain = end - tick;
        let (edge, facing) = if next.region > v.region {
            (hi, 1)
        } else {
            (lo, -1)
        };
        return (
            edge + (normal - edge) * remain as i64 / HANDOFF as i64,
            facing,
            -1,
            (remain * 255 / HANDOFF) as u8,
        );
    }
    (normal, if forward { 1 } else { -1 }, 0, 255)
}

impl Session {
    /// 最多六位真实在场的普通居民；未启用社区或缺少安全地形时返回空列表。
    pub(crate) fn bystanders(&self) -> Vec<Bystander> {
        let (Rules::Story(rules), Frame::Story(state)) = (&self.game.rules, self.frame()) else {
            return Vec::new();
        };
        let Some(world) = state.community.as_ref() else {
            return Vec::new();
        };
        let Some(scene) = rules.scenes.get(usize::from(state.scene)) else {
            return Vec::new();
        };
        let (Rules::Platform(terrain), Frame::Platform(_)) = (&scene.rules, state.current.as_ref())
        else {
            return Vec::new();
        };
        let Some(guides) = rules.guides.as_ref() else {
            return Vec::new();
        };
        let mut sizes = [0u16; 32];
        for guide in guides {
            let (Some(index), Some(life)) = (
                usize::from(guide.chapter).checked_sub(1),
                guide.life.as_ref(),
            ) else {
                continue;
            };
            let Some(n) = life.residents.checked_sub(guide.shifts.len() as u16) else {
                continue;
            };
            if let Some(size) = sizes.get_mut(index) {
                *size = n;
            }
        }
        let tick = u64::from(world.tick);
        let mut result = Vec::new();
        // 同一帧最多计算三个纵深通道，不按人口重复扫描障碍。
        let mut lanes: [Option<Option<(i64, i64, i64)>>; 3] = [None; 3];
        for page in (1..1024).step_by(64) {
            for visitor in world.schedule.present(state.scene, tick, page, 64) {
                // 槽位零已经代表整组具名居民，不能再把它绘制为普通人。
                if visitor.slot == 0
                    || visitor.slot >= sizes.get(usize::from(visitor.home)).copied().unwrap_or(0)
                {
                    continue;
                }
                let lane = if terrain.depth {
                    usize::from(visitor.slot % 3)
                } else {
                    1
                };
                let z = i64::from(terrain.spawn[2]) + (lane as i64 - 1) * 220;
                let Some((lo, hi, y)) = *lanes[lane].get_or_insert_with(|| corridor(terrain, z))
                else {
                    continue;
                };
                let (x, facing, transition, opacity) =
                    position(&world.schedule, visitor, tick, lo, hi);
                let (Ok(x), Ok(y), Ok(z)) = (i32::try_from(x), i32::try_from(y), i32::try_from(z))
                else {
                    continue;
                };
                result.push(Bystander {
                    home: visitor.home,
                    slot: visitor.slot,
                    foot: [x, y, z],
                    facing,
                    phase: visitor.phase,
                    transition,
                    opacity,
                });
                if result.len() == LIMIT {
                    return result;
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Pad, blueprint};
    use super::*;
    use uuid::Uuid;

    fn start() -> (super::super::super::Game, Session) {
        let raw = serde_json::json!({"title":"邻里","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,
            "parameters":{"guides":[
                {"chapter":1,"speaker":"林舟","greeting":"你好。","topics":[{"label":"路线","reply":"向东走。"}],
                 "life":{"faction":"绿林","rival":"赤盟","job":"信使","pace":25,"residents":4},
                 "shifts":[{"speaker":"小竹","greeting":"你好。","topics":[{"label":"交接","reply":"收到。"}],
                    "life":{"faction":"绿林","rival":"赤盟","job":"医师","pace":20}}]},
                {"chapter":2,"speaker":"小岚","greeting":"你好。","topics":[{"label":"路标","reply":"向南走。"}],
                 "life":{"faction":"赤盟","rival":"绿林","job":"守卫","pace":25,"residents":8}}]},
            "chapters":[{"title":"对岸","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2}]});
        let spec = blueprint::parse_current_chain_fixture(&raw.to_string()).unwrap();
        let game = spec
            .game(Uuid::from_u128(1251), Uuid::from_u128(1252))
            .unwrap();
        let session = game.clone().start(Uuid::from_u128(1253)).unwrap();
        (game, session)
    }

    #[test]
    fn real_population_is_bounded_stable_and_does_not_touch_save() {
        let (game, mut session) = start();
        assert!(session.bystanders().is_empty());
        assert!(session.control(Pad::default()).unwrap());
        let Frame::Story(state) = session.frame() else {
            panic!("需要故事帧")
        };
        let world = state.community.as_ref().unwrap();
        let people = session.bystanders();
        assert!(!people.is_empty() && people.len() <= LIMIT);
        for person in &people {
            let v = world
                .schedule
                .locate(person.home, person.slot, u64::from(world.tick))
                .unwrap();
            assert_eq!(v.region, state.scene);
            assert_ne!(person.slot, 0);
            assert!(person.slot < if person.home == 0 { 3 } else { 8 });
            assert!(matches!(person.facing, -1 | 1));
        }
        let saved = session.save().unwrap();
        assert_eq!(session.bystanders(), people);
        assert_eq!(session.save().unwrap(), saved);
        let restored = game.resume(session.cursor().run, &saved).unwrap();
        assert_eq!(restored.bystanders(), people);
        assert_eq!(restored.save().unwrap(), saved);
    }

    #[test]
    fn safe_corridor_excludes_static_and_moving_wall_sweep() {
        let (_, mut session) = start();
        assert!(session.control(Pad::default()).unwrap());
        let (Rules::Platform(base), _) = session.active() else {
            panic!("需要平台规则")
        };
        let mut terrain = base.clone();
        let floor = terrain.blocks[0].clone();
        terrain.blocks.truncate(1);
        let z = i64::from(terrain.spawn[2]);
        let y = floor.max[1];
        terrain.blocks.push(platform::Block {
            min: [1000, y, floor.min[2]],
            max: [1100, y + 900, floor.max[2]],
            kind: platform::Kind::Solid,
            travel: [200, 0, 0],
            half: 60,
        });
        let (lo, hi, _) = corridor(&terrain, z).unwrap();
        assert!(hi <= 850 || lo >= 1450, "净空不得穿过运动墙的包围范围");
        terrain.blocks[0].travel = [1, 0, 0];
        assert!(corridor(&terrain, z).is_none());
    }

    #[test]
    fn migration_uses_same_identity_and_direction_on_both_sides() {
        let population = Population::new(&[0, 1], 8, 23).unwrap();
        let (home, slot) = (0, 1);
        let change = (HANDOFF + 1..=2400u64)
            .find(|&tick| {
                population.locate(home, slot, tick - 1).unwrap().region
                    != population.locate(home, slot, tick).unwrap().region
            })
            .unwrap();
        let prior = population.locate(home, slot, change - 1).unwrap();
        let next = population.locate(home, slot, change).unwrap();
        let (_, a, outgoing, outgoing_opacity) =
            position(&population, prior, change - 1, 150, 2050);
        let (x, b, incoming, incoming_opacity) = position(&population, next, change, 150, 2050);
        assert_eq!((prior.home, prior.slot), (next.home, next.slot));
        assert_eq!((outgoing, incoming), (-1, 1));
        assert_eq!(a, b);
        assert_eq!(x, if b == 1 { 150 } else { 2050 });
        assert_eq!(outgoing_opacity, (255 / HANDOFF) as u8);
        assert_eq!(incoming_opacity, 0);
        let middle_in = population.locate(home, slot, change + HANDOFF / 2).unwrap();
        assert_eq!(
            position(&population, middle_in, change + HANDOFF / 2, 150, 2050).3,
            127
        );
        let middle_out = population.locate(home, slot, change - HANDOFF / 2).unwrap();
        assert_eq!(
            position(&population, middle_out, change - HANDOFF / 2, 150, 2050).3,
            127
        );
        let settled = population.locate(home, slot, change + HANDOFF).unwrap();
        assert_eq!(
            position(&population, settled, change + HANDOFF, 150, 2050).3,
            255
        );
    }
}
