//! 仅从已提交的固定步生成世界坐标和显示坐标。宿主按对象种类及 ID 绑定自己的模型、精灵与动作。
use super::{Frame, Rules, Session, View, sports, tactics};
use serde::Serialize;
type Vec3 = [f64; 3];
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum ObjectKind {
    Actor,
    Vehicle,
    Ball,
    Part,
    Platform,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Pose {
    pub kind: ObjectKind,
    pub id: u16,
    /// 世界毫米。实体使用足点，球使用球心，部件与支撑使用最小角。
    pub world: Vec3,
    pub projected: Vec3,
}
impl Session {
    pub fn poses(&self) -> Vec<Pose> {
        self.poses_for(self.view())
    }
    /// 同一运行代允许另一个观察视角；绝不重算战斗或消耗第二份随机序列。
    pub fn poses_for(&self, view: View) -> Vec<Pose> {
        use ObjectKind::*;
        let mut poses = Vec::new();
        let mut emit = |kind, id, world| {
            poses.push(Pose {
                kind,
                id,
                world,
                projected: view.project(world),
            })
        };
        let (rules, frame) = self.active();
        match (frame, rules) {
            (Frame::Arena(s), _) => {
                for (&id, b) in &s.bodies {
                    emit(Actor, id, [b.position[0], 0., b.position[1]]);
                }
            }
            (Frame::Platform(s), Rules::Platform(r)) => {
                emit(Actor, 0, s.foot.map(f64::from));
                for (id, b) in r.blocks.iter().enumerate() {
                    if !s.stomped.contains(&id) {
                        emit(Platform, id as u16, b.origin(s.tick).map(f64::from))
                    }
                }
            }
            (Frame::Duel(s), _) => {
                for (i, f) in s.fighters.iter().enumerate() {
                    emit(Actor, i as u16, [f.x as f64, f.y as f64, 0.])
                }
            }
            (Frame::Assembly(s), _) => {
                emit(Actor, 0, s.actor.map(f64::from));
                for b in &s.parts {
                    emit(Part, b.id, b.at.map(f64::from))
                }
            }
            (Frame::Road(s), Rules::Road(r)) => {
                // 车辆 ID 0 保留给玩家，对手按固定发车序号投影，超车时不交换身份。
                for (id, at) in s.rival_positions(r).into_iter().enumerate() {
                    emit(Vehicle, id as u16 + 1, at);
                }
                let p = s.position(r);
                emit(Actor, 0, p);
                emit(
                    Vehicle,
                    0,
                    if s.driving {
                        p
                    } else {
                        r.nodes[s.vehicle as usize].position.map(f64::from)
                    },
                );
            }
            (Frame::Sports(s), Rules::Sports(r)) => {
                for (&id, &[x, z]) in &s.positions {
                    emit(Actor, id, [x as f64, 0., z as f64]);
                }
                match &s.ball {
                    sports::Ball::Held(id) => {
                        let [x, z] = s.positions[id];
                        let y = match r.field {
                            sports::Field::Basket { .. } => 1500.,
                            sports::Field::Soccer { .. } => f64::from(r.radius),
                        };
                        emit(Ball, 0, [x as f64, y, z as f64])
                    }
                    sports::Ball::Flight { position, .. } => emit(Ball, 0, *position),
                    _ => {}
                }
            }
            (Frame::Tactics(_), _) | (Frame::Campaign(_), _) => {
                if let Ok((rules, state)) = self.board() {
                    for unit in &state.roster {
                        if unit.hp > 0 {
                            emit(Actor, unit.id, cell(rules, unit.cell))
                        }
                    }
                }
            }
            _ => unreachable!("固定规则和已提交帧由同一分派器产生"),
        }
        poses
    }
}
fn cell(r: &tactics::Rules, index: u16) -> Vec3 {
    let w = u16::from(r.width);
    [
        f64::from(index % w) * 1000. + 500.,
        f64::from(r.elevation[index as usize]) * 1000.,
        f64::from(index / w) * 1000. + 500.,
    ]
}
