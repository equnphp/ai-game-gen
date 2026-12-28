//! 60 Hz 弹丸只在本局存在。飞行步、触点、伤害和曳光使用同一条有向线段。
use super::{
    Gun, INVALID, capsule,
    math::{self, Ray, add, length, scale, sub},
    pick, scene, trails,
};
use crate::viewport::effects::{Batch, V};

const DT: f32 = 1. / 60.;
const LIFE: u8 = 75;
const LIMIT: usize = 16;

#[derive(Clone, Copy)]
pub(super) struct Player {
    pub previous: V,
    pub feet: V,
    pub size: [f32; 2],
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Stop {
    World {
        contact: pick::Contact,
        point: V,
        gun: Gun,
    },
    Player(Gun),
}

#[derive(Clone, Copy)]
struct Round {
    origin: V,
    pos: V,
    velocity: V,
    shooter: Option<usize>,
    gun: Gun,
    age: u8,
}

#[derive(Default)]
pub(super) struct Volley {
    flying: Vec<Round>,
    tails: trails::Trails,
}

impl Volley {
    // 最短射击间隔 5 步、最长寿命 75 步。另一队每个哨兵在此寿命内最多开火一次。
    pub fn launch(
        &mut self,
        origin: V,
        muzzle: V,
        aim: V,
        gun: Gun,
        shooter: Option<usize>,
    ) -> Result<(), String> {
        if self.flying.len() >= LIMIT {
            return Err("FPS_PROJECTILE_LIMIT".into());
        }
        let dir = math::normalize(sub(aim, muzzle)).ok_or(INVALID)?;
        let speed = if shooter.is_some() {
            27.
        } else {
            match gun {
                Gun::Mp5 => 82.,
                Gun::Ak47 => 110.,
                Gun::Rail => 132.,
                Gun::Pulse => 93.,
            }
        };
        self.flying.push(Round {
            origin,
            pos: muzzle,
            velocity: scale(dir, speed),
            shooter,
            gun,
            age: 0,
        });
        Ok(())
    }

    pub fn advance(
        &mut self,
        scene: &scene::Scene,
        bounds: &pick::BoundsCache,
        tick: u64,
        player: Option<Player>,
    ) -> Result<Vec<Stop>, String> {
        let mut stops = Vec::new();
        let mut keep = 0;
        for i in 0..self.flying.len() {
            let mut shot = self.flying[i];
            let owner = shot
                .shooter
                .map(|s| scene.objects.get(s).map(|o| o.id.as_str()).ok_or(INVALID))
                .transpose()?;
            // 枪口可能伸进薄墙。先查从发射者到枪口的短段，避免从墙后生成子弹。
            if shot.age == 0 && length(sub(shot.pos, shot.origin)) > 1e-5 {
                if let Some((_, stop)) =
                    shot.sweep(scene, bounds, owner, shot.origin, shot.pos, None)?
                {
                    stops.push(stop);
                    continue;
                }
            }
            let start = shot.pos;
            let drop = [0., -9.81 * DT, 0.];
            let end = add(start, scale(add(shot.velocity, scale(drop, 0.5)), DT));
            let contact = shot.sweep(scene, bounds, owner, start, end, player)?;
            let tip = contact.map_or(end, |x| x.0);
            self.tails
                .record(start, tip, tick, shot.gun == Gun::Rail, owner.is_some());
            if let Some((_, stop)) = contact {
                stops.push(stop);
                continue;
            }
            shot.pos = end;
            shot.velocity = add(shot.velocity, drop);
            shot.age += 1;
            if shot.age < LIFE {
                self.flying[keep] = shot;
                keep += 1;
            }
        }
        self.flying.truncate(keep);
        Ok(stops)
    }

    pub fn draw(&self, batch: &mut Batch, eye: V, tick: u64) {
        self.tails.draw(batch, eye, tick);
    }
}

impl Round {
    fn sweep(
        &self,
        scene: &scene::Scene,
        bounds: &pick::BoundsCache,
        owner: Option<&str>,
        start: V,
        end: V,
        player: Option<Player>,
    ) -> Result<Option<(V, Stop)>, String> {
        let delta = sub(end, start);
        let distance = length(delta);
        let dir = math::normalize(delta).ok_or(INVALID)?;
        // 三角形拾取忽略极近的自交。微量回溯前一段终点，覆盖恰落在分段边界的薄面。
        let bias = 0.00005;
        let ray = Ray {
            origin: sub(start, scale(dir, bias)),
            dir,
        };
        let world = match bounds.segment(scene, &ray, distance + bias + 0.000002, owner) {
            (pick::PickOutcome::Hit(h), Some(contact)) => {
                let point = h.world_hit;
                Some((
                    point,
                    Stop::World {
                        contact,
                        point,
                        gun: self.gun,
                    },
                ))
            }
            (pick::PickOutcome::Miss, _) => None,
            (pick::PickOutcome::Limit, _) => return Err("VIEWPORT_PICK_LIMIT".into()),
            _ => return Err(INVALID.into()),
        };
        // 以玩家起步位置作相对运动，掩体与胶囊同距时优先掩体。
        if let Some(player) = player {
            let base = if self.age == 0 {
                player.feet
            } else {
                player.previous
            };
            let relative = sub(end, sub(player.feet, base));
            if let Some(t) =
                capsule::first_contact(start, relative, base, player.size[0], player.size[1])
            {
                if world.is_none_or(|(p, _)| t * distance + 0.00001 < math::dot(sub(p, start), dir))
                {
                    return Ok(Some((add(start, scale(delta, t)), Stop::Player(self.gun))));
                }
            }
        }
        Ok(world)
    }
}
