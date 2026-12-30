//! 第一人称战斗的机械哨兵和人物共用分区、拾取与枪口协议。
mod blend_weights;
mod human;
pub(in crate::viewport) use human::motion_body::{preview_body, preview_motion};
pub(super) use human::residency::select as select_detail;
pub(super) use human::actor::Actor;
pub(super) fn pose_actor(scene:&mut scene::Scene,slot:usize,state:Pose,distance:f32,actor:Option<&Actor>){
    if let Some(a)=actor {
        if a.body.is_none(){human::residency::select_build(scene,slot,distance,a.build);}
        if let Some(parts)=scene.objects.get_mut(slot..slot.saturating_add(24)){
            human::posed(parts,state,Some(a))
        }
    }else{
        select_detail(scene,slot,distance);
        pose(scene,slot,state)
    }
}
// 最后一名人物倒地时也必须有完整的表现时间，不延长权威世界的生存期。
pub(super) const SETTLE_TICKS: u64 = 29;
use super::super::{
    math::{self, Mat4, Quat},
    mesh::Mesh,
    scene,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zone {
    Head,
    Torso,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
    Weapon,
}

#[derive(Clone, Copy)]
pub(super) struct Reaction {
    pub(super) zone: Zone,
    pub(super) tick: u64,
    pub(super) heavy: bool,
}

// 命中首帧保留可见反馈，随后两步到峰值，再平滑回到既有姿势。
// 只消费已提交的命中 tick，不缓存跨实例状态，也不提前播放未来事件。
fn reaction_power(hit: Reaction, tick: u64, duration: u64) -> f32 {
    let Some(age) = tick.checked_sub(hit.tick) else { return 0. };
    if age >= duration { return 0.; }
    let shape = match age {
        0 => 0.35,
        1 => 0.8,
        _ => {
            let left = (duration - age) as f32 / (duration - 2) as f32;
            left * left * (3. - 2. * left)
        }
    };
    shape * if hit.heavy { 1. } else { 0.65 }
}

// 各槽位对应同一实例的连续部件；枪支先于右臂判定。
pub(super) fn zone(relative_slot: usize) -> Option<Zone> {
    if matches!(relative_slot, 12 | 13) {
        return Some(Zone::Weapon);
    }
    Some(match PARTS.get(relative_slot)?.joint {
        Joint::Body => Zone::Torso,
        Joint::Head => Zone::Head,
        Joint::LeftArm => Zone::LeftArm,
        Joint::RightArm => Zone::RightArm,
        Joint::LeftThigh | Joint::LeftShin => Zone::LeftLeg,
        Joint::RightThigh | Joint::RightShin => Zone::RightLeg,
    })
}

#[derive(Clone, Copy)]
pub(super) struct Pose {
    pub(super) at: [f32; 3],
    pub(super) player: [f32; 3],
    // 固定步传入最近移动方向与动作包络；仅作用在可见模型，不改变寻路与发射时刻。
    pub(super) travel: [f32; 3],
    pub(super) throwing: f32,
    pub(super) aim_blend: f32,
    pub(super) phase: f32,
    pub(super) motion: f32,
    pub(super) tick: u64,
    pub(super) flash_until: u64,
    pub(super) hurt_until: u64,
    pub(super) down_at: Option<u64>,
    pub(super) aiming: bool,
    pub(super) reaction: Option<Reaction>,
    // 每帧重新计算颜色时都要回到这套外观的底色，不能被姿态更新冲掉。
    pub(super) outfit: Outfit,
}

#[derive(Clone, Copy)]
struct Part {
    center: [f32; 3],
    size: [f32; 3],
    color: [f32; 3],
    joint: Joint,
    light: bool,
}

#[derive(Clone, Copy)]
enum Joint {
    Body,
    Head,
    LeftArm,
    RightArm,
    LeftThigh,
    RightThigh,
    LeftShin,
    RightShin,
}

const RED: [f32; 3] = [0.72, 0.16, 0.10];
const WHITE: [f32; 3] = [0.82, 0.86, 0.86];
const DARK: [f32; 3] = [0.12, 0.16, 0.19];
const METAL: [f32; 3] = [0.31, 0.36, 0.38];
const AMBER: [f32; 3] = [1.0, 0.52, 0.08];

// 对话给出的敌人外观：作战服、护目镜和护甲分别配色。识别色、关节和胸口指示灯保持不变。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cloth {
    Woodland,
    Desert,
    Urban,
    HumanUrban,
    HumanWoodland,
    HumanDesert,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Lens {
    Amber,
    Smoke,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Plate {
    Olive,
    Sand,
    Black,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Outfit {
    pub cloth: Cloth,
    pub lens: Lens,
    pub plate: Plate,
}
impl Default for Outfit {
    fn default() -> Self {
        Self {
            cloth: Cloth::Woodland,
            lens: Lens::Amber,
            plate: Plate::Olive,
        }
    }
}
impl Cloth {
    fn human(self) -> bool {
        matches!(
            self,
            Self::HumanUrban | Self::HumanDesert | Self::HumanWoodland
        )
    }

    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Woodland => [0.30, 0.35, 0.25],
            Self::Desert => [0.70, 0.61, 0.44],
            Self::Urban => [0.40, 0.43, 0.47],
            Self::HumanUrban => [0.44, 0.475, 0.494],
            Self::HumanWoodland => [0.38, 0.414, 0.266],
            Self::HumanDesert => [0.703, 0.578, 0.407],
        }
    }
}
impl Lens {
    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Amber => AMBER,
            Self::Smoke => [0.16, 0.18, 0.21],
        }
    }
}
impl Plate {
    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Olive => [0.27, 0.30, 0.20],
            Self::Sand => [0.62, 0.54, 0.39],
            Self::Black => [0.09, 0.10, 0.11],
        }
    }
}
impl Outfit {
    // 枚举已由 Core 校验；缺项或未知值只用于防御，回到默认外观。
    pub fn read(value: &serde_json::Value) -> Self {
        let cloth = match value["outfit"].as_str() {
            Some("desert") => Cloth::Desert,
            Some("urban") => Cloth::Urban,
            Some("human_urban") => Cloth::HumanUrban,
            Some("human_woodland") => Cloth::HumanWoodland,
            Some("human_desert") => Cloth::HumanDesert,
            _ => Cloth::Woodland,
        };
        let lens = match value["goggles"].as_str() {
            Some("smoke") => Lens::Smoke,
            _ => Lens::Amber,
        };
        let plate = match value["armor"].as_str() {
            Some("sand") => Plate::Sand,
            Some("black") => Plate::Black,
            _ => Plate::Olive,
        };
        Self { cloth, lens, plate }
    }
    fn dress(self, index: usize, base: [f32; 3]) -> [f32; 3] {
        // 白色部件是作战服，金属色是护甲；只有第 5 槽的护目镜换镜片，胸口灯保持琥珀色。
        if base == WHITE {
            self.cloth.color()
        } else if base == METAL {
            self.plate.color()
        } else if index == 5 && base == AMBER {
            self.lens.color()
        } else {
            base
        }
    }
}

// 槽 0 的中心固定为 1.2 米；躯干轮廓位于寻路半径内，枪管可向前伸出。
const PARTS: [Part; 24] = [
    Part {
        center: [0., 1.20, 0.],
        size: [0.55, 0.55, 0.35],
        color: RED,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 0.88, 0.],
        size: [0.39, 0.22, 0.29],
        color: DARK,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 1.31, -0.22],
        size: [0.38, 0.39, 0.13],
        color: METAL,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 1.66, 0.],
        size: [0.40, 0.36, 0.38],
        color: WHITE,
        joint: Joint::Head,
        light: false,
    },
    Part {
        center: [0., 1.68, 0.20],
        size: [0.33, 0.14, 0.06],
        color: DARK,
        joint: Joint::Head,
        light: false,
    },
    Part {
        center: [0., 1.68, 0.235],
        size: [0.23, 0.055, 0.025],
        color: AMBER,
        joint: Joint::Head,
        light: true,
    },
    Part {
        center: [-0.34, 1.40, 0.],
        size: [0.23, 0.20, 0.33],
        color: WHITE,
        joint: Joint::LeftArm,
        light: false,
    },
    Part {
        center: [0.34, 1.40, 0.],
        size: [0.23, 0.20, 0.33],
        color: WHITE,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [-0.34, 1.18, 0.],
        size: [0.16, 0.32, 0.20],
        color: METAL,
        joint: Joint::LeftArm,
        light: false,
    },
    Part {
        center: [0.34, 1.18, 0.],
        size: [0.16, 0.32, 0.20],
        color: METAL,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [-0.34, 1.04, 0.12],
        size: [0.16, 0.16, 0.37],
        color: WHITE,
        joint: Joint::LeftArm,
        light: false,
    },
    Part {
        center: [0.34, 1.04, 0.12],
        size: [0.16, 0.16, 0.37],
        color: WHITE,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [0.34, 1.09, 0.34],
        size: [0.14, 0.16, 0.38],
        color: DARK,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [0.34, 1.09, 0.59],
        size: [0.09, 0.09, 0.17],
        color: METAL,
        joint: Joint::RightArm,
        light: false,
    },
    Part {
        center: [-0.16, 0.69, 0.],
        size: [0.23, 0.35, 0.25],
        color: WHITE,
        joint: Joint::LeftThigh,
        light: false,
    },
    Part {
        center: [0.16, 0.69, 0.],
        size: [0.23, 0.35, 0.25],
        color: WHITE,
        joint: Joint::RightThigh,
        light: false,
    },
    Part {
        center: [-0.16, 0.32, 0.],
        size: [0.19, 0.36, 0.22],
        color: METAL,
        joint: Joint::LeftShin,
        light: false,
    },
    Part {
        center: [0.16, 0.32, 0.],
        size: [0.19, 0.36, 0.22],
        color: METAL,
        joint: Joint::RightShin,
        light: false,
    },
    Part {
        center: [-0.16, 0.08, 0.07],
        size: [0.25, 0.16, 0.36],
        color: RED,
        joint: Joint::LeftShin,
        light: false,
    },
    Part {
        center: [0.16, 0.08, 0.07],
        size: [0.25, 0.16, 0.36],
        color: RED,
        joint: Joint::RightShin,
        light: false,
    },
    Part {
        center: [-0.16, 0.49, 0.12],
        size: [0.21, 0.15, 0.10],
        color: RED,
        joint: Joint::LeftShin,
        light: false,
    },
    Part {
        center: [0.16, 0.49, 0.12],
        size: [0.21, 0.15, 0.10],
        color: RED,
        joint: Joint::RightShin,
        light: false,
    },
    Part {
        center: [0., 1.20, 0.19],
        size: [0.31, 0.31, 0.08],
        color: DARK,
        joint: Joint::Body,
        light: false,
    },
    Part {
        center: [0., 1.20, 0.24],
        size: [0.13, 0.13, 0.03],
        color: AMBER,
        joint: Joint::Body,
        light: true,
    },
];

// 八边形截面让装甲具有切角与真实硬边法线，避免每块都呈现同样的直角盒。
fn armor(size: [f32; 3]) -> Mesh {
    let [x, y, z] = size.map(|v| v * 0.5);
    let c = (x.min(z) * 0.28).min(0.045);
    let ring = [
        (-x + c, -z),
        (x - c, -z),
        (x, -z + c),
        (x, z - c),
        (x - c, z),
        (-x + c, z),
        (-x, z - c),
        (-x, -z + c),
    ];
    let mut mesh = Mesh::default();
    for i in 0..8 {
        let (ax, az) = ring[i];
        let (bx, bz) = ring[(i + 1) % 8];
        let normal = math::normalize([bz - az, 0., ax - bx]).unwrap_or([0., 0., 1.]);
        let base = mesh.positions.len() as u32;
        mesh.positions
            .extend([[ax, -y, az], [ax, y, az], [bx, y, bz], [bx, -y, bz]]);
        mesh.normals.extend([normal; 4]);
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    for (height, normal, top) in [(y, [0., 1., 0.], true), (-y, [0., -1., 0.], false)] {
        let base = mesh.positions.len() as u32;
        for &(px, pz) in &ring {
            mesh.positions.push([px, height, pz]);
            mesh.normals.push(normal);
        }
        for i in 1..7u32 {
            if top {
                mesh.indices.extend([base, base + i + 1, base + i]);
            } else {
                mesh.indices.extend([base, base + i, base + i + 1]);
            }
        }
    }
    mesh
}

pub(super) fn spawn(scene: &mut scene::Scene, id: &str) -> usize {
    spawn_dressed(scene, id, Outfit::default())
}

pub(super) fn spawn_dressed(scene: &mut scene::Scene, id: &str, outfit: Outfit) -> usize {
    if outfit.cloth.human() {
        return human::spawn(scene, id, outfit);
    }
    let slot = scene.objects.len();
    for (index, part) in PARTS.into_iter().enumerate() {
        scene.objects.push(scene::DrawObject {
            id: id.to_owned(),
            name: String::new(),
            kind: if part.light {
                "sentinel-light"
            } else {
                "sentinel"
            }
            .into(),
            color: outfit.dress(index, part.color),
            world: Mat4::translation(part.center),
            pickable: true,
            shape: scene::Shape::Solid {
                mesh: armor(part.size),
            },
        });
    }
    slot
}

/// 仅在开局冻结拾取包围盒和 GPU 几何之前调用，旧角色及其他实例不变。
pub(super) fn equip(scene: &mut scene::Scene, slot: usize, gun: super::Gun) {
    let Some(end) = slot.checked_add(PARTS.len()) else {
        return;
    };
    if let Some(objects) = scene.objects.get_mut(slot..end) {
        human::equip(objects, gun.label());
    }
}

/// 从已解算的手套关节取掌心，旧外观没有这个动作。
pub(super) fn throw_palm(scene: &scene::Scene, slot: usize, outfit: Outfit) -> Option<[f32; 3]> {
    if !outfit.cloth.human() {
        return None;
    }
    Some(
        scene
            .objects
            .get(slot + 11)?
            .world
            .transform_point(human::PALM),
    )
}

/// 固定步投出时使用同一帧的观察朝向，避免从不可见的敌人中心产生手雷。旧机械角色仍在原点投出。
pub(super) fn throw_origin(at: [f32; 3], look: [f32; 3], outfit: Outfit) -> [f32; 3] {
    if !outfit.cloth.human() {
        return math::add(at, [0., 1.63, 0.]);
    }
    let dir = math::sub(look, at);
    let face = Quat::from_axis_angle([0., 1., 0.], dir[0].atan2(dir[2]));
    math::add(at, face.rotate(human::throw_target(0.5, [0.; 3])))
}

/// 枪口使用第 13 槽枪管实际端点，复用该部件当前关节与朝向。
pub(super) fn muzzle(scene: &scene::Scene, slot: usize) -> Option<[f32; 3]> {
    let end = slot.checked_add(PARTS.len())?;
    let parts = scene.objects.get(slot..end)?;
    let world = &parts[13].world;
    if !world.is_finite() {
        return None;
    }
    let tip = if parts[0].kind == "sentinel-human" {
        human::tip(&parts[13].kind)
    } else {
        [0., 0., PARTS[13].size[2] * 0.5]
    };
    let position = world.transform_point(tip);
    position
        .iter()
        .all(|value| value.is_finite())
        .then_some(position)
}

fn around(pivot: [f32; 3], angle: f32) -> Mat4 {
    Mat4::translation(pivot)
        * Quat::from_axis_x(angle).to_mat4()
        * Mat4::translation([-pivot[0], -pivot[1], -pivot[2]])
}

pub(super) fn pose(scene: &mut scene::Scene, slot: usize, state: Pose) {
    let Some(end) = slot.checked_add(PARTS.len()) else {
        return;
    };
    let Some(objects) = scene.objects.get_mut(slot..end) else {
        return;
    };
    if objects[0].kind == "sentinel-human" {
        return human::pose(objects, state);
    }
    let to = math::sub(state.player, state.at);
    let yaw = to[0].atan2(to[2]);
    let fall = state
        .down_at
        .map_or(0., |t| (state.tick.saturating_sub(t) as f32 / 22.).min(1.));
    let root = Mat4::from_trs(
        math::add(state.at, [0., 0.25 * fall, 0.]),
        Quat::from_axis_angle([0., 1., 0.], yaw),
        [1.; 3],
    ) * around([0., 0., 0.], -1.55 * fall);
    let gait = state.phase.sin() * state.motion.clamp(0., 1.) * (1. - fall);
    let swing = 0.48 * gait;
    let idle = ((state.tick % 251) as f32 * std::f32::consts::TAU / 251.).sin()
        * 0.025 * (1. - state.motion.clamp(0., 1.));
    let recoil = if state.tick < state.flash_until {
        (state.flash_until.saturating_sub(state.tick) as f32 / 8.).min(1.)
    } else {
        0.
    };
    // 固定步已经渐变 aim_blend；旧调用方只传 aiming 时仍保留原有抬枪行为。
    let aim = if state.aiming && state.aim_blend <= 0. { 1. } else { state.aim_blend.clamp(0., 1.) };
    let pitch = (to[1] - 1.09)
        .atan2((to[0] * to[0] + to[2] * to[2]).sqrt())
        .clamp(-0.5, 0.5) * aim;
    // 普通反应 12 步、重击 16 步；未来事件不提前触发，致命倒地时逐渐让位给倒地姿态。
    let response = state.reaction.and_then(|hit| {
        let age = state.tick.checked_sub(hit.tick)?;
        let duration = if hit.heavy { 16 } else { 12 };
        if age >= duration {
            return None;
        }
        Some((hit.zone, reaction_power(hit, state.tick, duration) * (1. - fall)))
    });
    let hit = |zone| {
        response
            .filter(|(z, _)| *z == zone)
            .map_or(0., |(_, power)| power)
    };
    let upper = around([0., 0.86, 0.], -0.22 * hit(Zone::Torso));
    let head = upper * around([0., 1.47, 0.], -0.38 * hit(Zone::Head));
    let left_hip = around([-0.16, 0.87, 0.], swing - 0.18 * hit(Zone::LeftLeg));
    let right_hip = around([0.16, 0.87, 0.], -swing - 0.18 * hit(Zone::RightLeg));
    let left_knee = left_hip
        * around(
            [-0.16, 0.50, 0.],
            -0.65 * gait.max(0.) - 0.38 * hit(Zone::LeftLeg),
        );
    let right_knee = right_hip
        * around(
            [0.16, 0.50, 0.],
            -0.65 * (-gait).max(0.) - 0.38 * hit(Zone::RightLeg),
        );
    let left_arm = upper
        * around(
            [-0.34, 1.40, 0.],
            -0.24 * gait * (1. - 0.7 * aim) + idle * (1. - 0.7 * aim) - 0.42 * hit(Zone::LeftArm),
        );
    let right_arm = upper
        * around(
            [0.34, 1.40, 0.],
            0.20 * gait * (1. - 0.7 * aim) + idle * (1. - 0.7 * aim)
                - pitch - recoil * 0.23 - 0.42 * hit(Zone::RightArm),
        );

    for (index, (object, part)) in objects.iter_mut().zip(PARTS.iter()).enumerate() {
        let joint = match part.joint {
            Joint::Body => upper,
            Joint::Head => head,
            Joint::LeftArm => left_arm,
            Joint::RightArm => right_arm,
            Joint::LeftThigh => left_hip,
            Joint::RightThigh => right_hip,
            Joint::LeftShin => left_knee,
            Joint::RightShin => right_knee,
        };
        let weapon_kick = if zone(index) == Some(Zone::Weapon) {
            hit(Zone::Weapon)
        } else {
            0.
        };
        object.world = root
            * joint
            * Mat4::translation([0., 0., -0.09 * weapon_kick])
            * Mat4::translation(part.center);
        object.pickable = state.down_at.is_none();
        let base = state.outfit.dress(index, part.color);
        object.color = if state.down_at.is_some() {
            [base[0] * 0.35, base[1] * 0.35, base[2] * 0.35]
        } else if response.is_some_and(|(z, _)| zone(index) == Some(z)) {
            let strength = response.map_or(0., |(_, power)| power);
            std::array::from_fn(|i| base[i] + ([1., 0.72, 0.52][i] - base[i]) * strength)
        } else if state.reaction.is_none() && state.tick < state.hurt_until {
            [1., 0.72, 0.52]
        } else if (part.light && state.aiming) || (index == 13 && recoil > 0.) {
            [1., 0.88, 0.32]
        } else {
            base
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Pose {
        Pose {
            at: [1., 0., 2.],
            player: [1., 1.6, 8.],
            travel: [0.; 3],
            throwing: 0.,
            aim_blend: 0.,
            phase: 0.,
            motion: 0.,
            tick: 20,
            flash_until: 0,
            hurt_until: 0,
            down_at: None,
            aiming: false,
            reaction: None,
            outfit: Outfit::default(),
        }
    }

    #[test]
    fn hit_envelope_has_visible_attack_and_smooth_bounded_release() {
        for (heavy, duration) in [(false, 12), (true, 16), (false, 13), (true, 18)] {
            let hit = Reaction { zone: Zone::Torso, tick: 30, heavy };
            assert_eq!(reaction_power(hit, 29, duration), 0.);
            let first = reaction_power(hit, 30, duration);
            let second = reaction_power(hit, 31, duration);
            let peak = reaction_power(hit, 32, duration);
            assert!(first > 0. && first < second && second < peak && peak <= 1.);
            let mut last = peak;
            for age in 3..duration {
                let value = reaction_power(hit, 30 + age, duration);
                assert!(value >= 0. && value <= last);
                last = value;
            }
            assert_eq!(reaction_power(hit, 30 + duration, duration), 0.);
            assert_eq!(reaction_power(hit, u64::MAX, duration), 0.);
        }
    }

    // 外观底色在每次姿态更新后保留，受击与倒地只在其上叠加。
    #[test]
    fn outfit_survives_pose_and_keeps_lights_and_accents() {
        let mut scene = scene::Scene::default();
        let first = spawn_dressed(
            &mut scene,
            "one",
            Outfit {
                cloth: Cloth::Desert,
                lens: Lens::Smoke,
                plate: Plate::Black,
            },
        );
        let mut s = state();
        s.outfit = Outfit {
            cloth: Cloth::Desert,
            lens: Lens::Smoke,
            plate: Plate::Black,
        };
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first + 3].color, Cloth::Desert.color());
        assert_eq!(scene.objects[first + 5].color, Lens::Smoke.color());
        assert_eq!(scene.objects[first + 2].color, Plate::Black.color());
        assert_eq!(scene.objects[first + 23].color, AMBER);
        assert_eq!(scene.objects[first].color, RED);
        s.tick = 21;
        s.hurt_until = 30;
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first + 3].color, [1., 0.72, 0.52]);
        s.tick = 40;
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first + 3].color, Cloth::Desert.color());
    }

    #[test]
    fn spawn_is_contiguous_and_keeps_chest_target() {
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "alpha");
        let second = spawn(&mut scene, "beta");
        assert_eq!(
            (first, second, scene.objects.len()),
            (0, PARTS.len(), 2 * PARTS.len())
        );
        assert!(
            scene.objects[first..second]
                .iter()
                .all(|o| o.id == "alpha" && o.pickable)
        );
        pose(&mut scene, first, state());
        assert_eq!(
            scene.objects[first].world.transform_point([0.; 3]),
            [1., 1.2, 2.]
        );
        assert!(
            scene.objects[first..second]
                .iter()
                .all(|o| matches!(&o.shape, scene::Shape::Solid { mesh } if mesh.is_valid()))
        );
    }

    #[test]
    fn gait_recoil_and_fall_change_only_the_selected_sentinel() {
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "alpha");
        let other = spawn(&mut scene, "beta");
        let untouched = scene.objects[other].world;
        let mut s = state();
        pose(&mut scene, first, s);
        let resting_foot = scene.objects[first + 18].world;
        let resting_gun = scene.objects[first + 13].world;
        s.phase = std::f32::consts::FRAC_PI_2;
        s.motion = 1.;
        s.flash_until = s.tick + 8;
        pose(&mut scene, first, s);
        assert_ne!(scene.objects[first + 18].world, resting_foot);
        assert_ne!(scene.objects[first + 13].world, resting_gun);
        s.down_at = Some(s.tick);
        pose(&mut scene, first, s);
        let start = scene.objects[first].world;
        assert!(scene.objects[first..other].iter().all(|o| !o.pickable));
        s.tick += 22;
        pose(&mut scene, first, s);
        let fallen = scene.objects[first].world;
        assert_ne!(start, fallen);
        s.tick += 10;
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first].world, fallen);
        assert_eq!(scene.objects[other].world, untouched);
    }

    #[test]
    fn slots_map_to_actual_joints_and_weapon() {
        for (slot, expected) in [
            (0, Zone::Torso),
            (3, Zone::Head),
            (5, Zone::Head),
            (6, Zone::LeftArm),
            (7, Zone::RightArm),
            (12, Zone::Weapon),
            (13, Zone::Weapon),
            (14, Zone::LeftLeg),
            (15, Zone::RightLeg),
            (18, Zone::LeftLeg),
            (21, Zone::RightLeg),
            (23, Zone::Torso),
        ] {
            assert_eq!(zone(slot), Some(expected));
        }
        assert_eq!(zone(PARTS.len()), None);
    }

    #[test]
    fn local_reactions_decay_without_moving_other_sentinel() {
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "one");
        let other = spawn(&mut scene, "two");
        let mut s = state();
        pose(&mut scene, first, s);
        let baseline: Vec<_> = scene.objects[first..other]
            .iter()
            .map(|o| (o.world, o.color))
            .collect();
        let untouched = scene.objects[other].world;
        for (body, slot) in [
            (Zone::Head, 3),
            (Zone::Torso, 0),
            (Zone::LeftArm, 8),
            (Zone::RightArm, 9),
            (Zone::LeftLeg, 18),
            (Zone::RightLeg, 19),
            (Zone::Weapon, 13),
        ] {
            s.reaction = Some(Reaction {
                zone: body,
                tick: 20,
                heavy: false,
            });
            s.tick = 20;
            pose(&mut scene, first, s);
            assert_ne!(scene.objects[first + slot].world, baseline[slot].0);
            assert_ne!(scene.objects[first + slot].color, baseline[slot].1);
            assert_eq!(scene.objects[other].world, untouched);
            s.tick = 32;
            let reaction = s.reaction;
            s.reaction = None;
            pose(&mut scene, first, s);
            let settled = (
                scene.objects[first + slot].world,
                scene.objects[first + slot].color,
            );
            s.reaction = reaction;
            pose(&mut scene, first, s);
            assert_eq!(
                (
                    scene.objects[first + slot].world,
                    scene.objects[first + slot].color
                ),
                settled
            );
            s.tick = 20;
        }
        s.reaction = Some(Reaction {
            zone: Zone::Head,
            tick: 25,
            heavy: true,
        });
        s.tick = 24;
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first + 3].world, baseline[3].0);
        s.tick = 40;
        pose(&mut scene, first, s);
        assert_ne!(scene.objects[first + 3].world, baseline[3].0);
        s.tick = 41;
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first + 3].world, baseline[3].0);
    }

    #[test]
    fn lethal_reaction_yields_to_fall_and_keeps_body_unpickable() {
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "one");
        let mut s = state();
        s.reaction = Some(Reaction {
            zone: Zone::Head,
            tick: 20,
            heavy: true,
        });
        s.down_at = Some(20);
        pose(&mut scene, first, s);
        assert!(scene.objects.iter().all(|o| !o.pickable));
        s.tick = 42;
        pose(&mut scene, first, s);
        let fallen = scene.objects[first + 3].world;
        s.tick = 60;
        pose(&mut scene, first, s);
        assert_eq!(scene.objects[first + 3].world, fallen);
        assert!(scene.objects.iter().all(|o| !o.pickable));
    }

    #[test]
    fn muzzle_tracks_gun_pose_and_checks_complete_slot_range() {
        let mut scene = scene::Scene::default();
        let first = spawn(&mut scene, "one");
        assert!(muzzle(&scene, usize::MAX).is_none());
        assert!(muzzle(&scene, 1).is_none());
        let mut s = state();
        pose(&mut scene, first, s);
        let initial = muzzle(&scene, first).unwrap();
        assert_eq!(
            initial,
            scene.objects[first + 13]
                .world
                .transform_point([0., 0., PARTS[13].size[2] * 0.5])
        );
        s.aiming = true;
        s.player[1] += 3.;
        pose(&mut scene, first, s);
        let aimed = muzzle(&scene, first).unwrap();
        assert_ne!(aimed, initial);
        assert_eq!(
            aimed,
            scene.objects[first + 13]
                .world
                .transform_point([0., 0., PARTS[13].size[2] * 0.5])
        );
    }
}
