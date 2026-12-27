//! 用同一份真实 Core B 版规则取小角色，装备与技能均为本局显式参数。
use super::gate_tests::{body, load, named_id, sample};
use super::*;
use uuid::Uuid;

pub(super) fn id(n: u8) -> Uuid {
    Uuid::from_u128(0x8816a3dd_9d95_44dd_9314_221a3b778c00 + u128::from(n))
}

pub(super) fn skill() -> MeleeSkill {
    MeleeSkill {
        id: id(90),
        damage: 10,
        reach_mm: 500,
        half_angle_deg: 45,
        stamina: 5,
        windup: 0,
        active: 1,
        recovery: 0,
        cooldown: 0,
        hitstun: 0,
        knockback_mm: 0,
        interruptible: true,
        blockable: true,
    }
}
pub(super) fn fighter(n: u8, position: [f64; 2]) -> Combatant {
    let sample = sample("GG_MOTION_SAMPLES=");
    let actor_id = named_id(body(&sample[1]), "actors", "小角色");
    Combatant {
        member: CrowdMember {
            id: id(n),
            actor_id,
            position,
            heading: 0.,
            priority: 0,
            wait_ticks: 180,
            behavior: CrowdBehavior::Idle,
        },
        stats: CombatStats {
            team: u16::from(n),
            max_hp: 100,
            max_stamina: 100,
            hp_regen_per_second: 0,
            stamina_regen_per_second: 0,
            protection_ticks: 0,
            block_cost: 10,
            block_half_angle_deg: 60,
        },
        skills: vec![id(90)],
        automatic: None,
    }
}
pub(super) fn map() -> (StaticMap, String) {
    let samples = sample("GG_MOTION_SAMPLES=");
    (
        load(&samples[1]).unwrap(),
        body(&samples[1])["entryZoneId"]
            .as_str()
            .unwrap()
            .to_string(),
    )
}
pub(super) fn start(actors: Vec<Combatant>, skills: Vec<MeleeSkill>) -> CombatSession {
    let (map, zone) = map();
    CombatSession::start(&map, &zone, actors, skills, None).unwrap()
}

pub(super) fn strike(who: u8, target: u8, heading: f64) -> CombatCommand {
    CombatCommand {
        id: id(who),
        order: CombatOrder::Strike {
            skill: id(90),
            target: id(target),
            heading,
        },
    }
}
pub(super) fn defend(who: u8, heading: f64) -> CombatCommand {
    CombatCommand {
        id: id(who),
        order: CombatOrder::Defend { heading },
    }
}
pub(super) fn step<'a>(game: &'a mut CombatSession, cmd: &[CombatCommand]) -> &'a CombatFrame {
    game.step(game.token(), cmd).unwrap()
}
