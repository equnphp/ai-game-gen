//! 按已确认配方装配单区真实战斗；跨区状态迁移由外层负责。
use super::adventure_id;
use super::recipe::Recipe;
use super::*;

/// 每次只创建当前区域的敌人与奖励；所有运行规则都交给 CombatSession 校验和执行。
pub(super) fn build(
    map: &StaticMap,
    zone: &str,
    r: &Recipe,
    index: usize,
) -> std::result::Result<CombatSession, &'static str> {
    r.validate()?;
    if index >= r.regions.len() || zone != adventure_id(20 + index as u8).to_string() {
        return Err("ADVENTURE_RECIPE_INVALID");
    }
    let player_id = adventure_id(1);
    let enemy_id = adventure_id(2 + index as u8);
    let actor_id = adventure_id(10).to_string();
    let basic_id = adventure_id(90);
    let shot_id = adventure_id(91);
    let ultimate_id = adventure_id(92);
    let enemy_skill_id = adventure_id(93);
    let poison_id = adventure_id(51);
    let weapon_id = adventure_id(71);
    let medicine_id = adventure_id(73);

    let stats = |team, hp| CombatStats {
        team,
        max_hp: hp,
        max_stamina: 100,
        hp_regen_per_second: 0,
        stamina_regen_per_second: 10,
        protection_ticks: 0,
        block_cost: 5,
        block_half_angle_deg: 60,
    };
    let member = |id, position, heading, behavior| CrowdMember {
        id,
        actor_id: actor_id.clone(),
        position,
        heading,
        priority: 0,
        behavior,
        wait_ticks: 180,
    };
    let home = [6500., 4500.];
    let player = Combatant {
        member: member(
            player_id,
            [2500., 4500.],
            std::f64::consts::FRAC_PI_2,
            CrowdBehavior::Idle,
        ),
        stats: stats(1, r.hp),
        skills: vec![basic_id],
        automatic: None,
    };
    let enemy = Combatant {
        member: member(
            enemy_id,
            home,
            -std::f64::consts::FRAC_PI_2,
            CrowdBehavior::Guard {
                patrol: Patrol::new(vec![home], 0, r.aggro, 900, 120)?,
                target: Some(player_id),
            },
        ),
        stats: stats(2, r.enemy_hp),
        skills: vec![enemy_skill_id],
        automatic: Some(enemy_skill_id),
    };

    let growth = GrowthTable::new(vec![
        LevelStep {
            xp: 0,
            bonus: StatBonus::default(),
        },
        LevelStep {
            xp: u64::from(r.level_xp),
            bonus: StatBonus {
                attack: r.bonus,
                ..Default::default()
            },
        },
        LevelStep {
            xp: u64::from(r.level_xp) * 2,
            bonus: StatBonus {
                attack: r.bonus * 2,
                ..Default::default()
            },
        },
    ])?;
    let setup = ProgressionSetup {
        items: vec![
            ItemDef {
                id: weapon_id,
                stack_limit: 1,
                kind: ItemKind::Gear {
                    slot: GearSlot::Weapon,
                    bonus: StatBonus {
                        attack: r.bonus,
                        ..Default::default()
                    },
                },
            },
            ItemDef {
                id: medicine_id,
                stack_limit: 99,
                kind: ItemKind::Remedy {
                    hp: 30,
                    stamina: 20,
                },
            },
        ],
        // 四区武器各占一格，药品可堆叠；预留空间给跨区持有的全部奖励。
        characters: vec![CharacterKit {
            actor: player_id,
            capacity: 12,
            growth,
            xp: 0,
            inventory: vec![ItemGrant {
                item: medicine_id,
                count: 2,
            }],
            equipment: vec![],
        }],
        rewards: vec![DefeatReward {
            victim: enemy_id,
            xp: u64::from(r.xp),
            loot: vec![
                ItemGrant {
                    item: weapon_id,
                    count: 1,
                },
                ItemGrant {
                    item: medicine_id,
                    count: 1,
                },
            ],
        }],
        pickup_mm: 1200,
        gear_rules: Default::default(),
        remedy_cooldown: 60,
    };
    let tree = SkillTree::new(
        vec![
            SkillNode {
                skill: shot_id,
                requires: vec![],
                min_level: 1,
                cost: 1,
            },
            SkillNode {
                skill: ultimate_id,
                requires: vec![shot_id],
                min_level: r.unlock as u16,
                cost: 1,
            },
        ],
        1,
        1,
    )?;
    let poison = EffectDef {
        id: poison_id,
        kind: EffectKind::Poison,
        magnitude: r.poison,
        // 最慢技能冷却为 100 步，持续期覆盖三次真实命中以允许叠满三层。
        duration: 360,
        interval: 30,
        max_stacks: r.stacks,
    };
    let projectile = ProjectileSpec {
        // 配方是毫米/秒，执行器每固定步飞行的距离是毫米/步。
        speed_mm: r.speed.div_ceil(60),
        radius_mm: 25,
        lifetime: 200,
    };
    let rules = AdventureRules {
        trees: [(player_id, tree)].into(),
        effects: [(poison_id, poison)].into(),
        skills: [
            (
                shot_id,
                SkillBehavior {
                    projectile: Some(projectile),
                    effects: vec![EffectLink {
                        effect: poison_id,
                        trigger: EffectTrigger::OnHit,
                        mode: StackMode::Stack,
                    }],
                },
            ),
            (
                ultimate_id,
                SkillBehavior {
                    projectile: Some(projectile),
                    effects: vec![],
                },
            ),
        ]
        .into(),
        brains: [(
            enemy_id,
            EnemyBrain {
                skills: vec![enemy_skill_id],
                forget_ticks: 120,
            },
        )]
        .into(),
    };
    let basic = MeleeSkill {
        id: basic_id,
        reach_mm: 800,
        half_angle_deg: 60,
        damage: r.damage,
        stamina: 0,
        windup: 0,
        active: 1,
        recovery: 0,
        cooldown: 20,
        hitstun: 0,
        interruptible: true,
        blockable: true,
        knockback_mm: 0,
    };
    let shot = MeleeSkill {
        id: shot_id,
        reach_mm: 6000,
        stamina: 3,
        cooldown: u32::from(r.cooldown),
        ..basic
    };
    let ultimate = MeleeSkill {
        id: ultimate_id,
        reach_mm: 7000,
        damage: r.damage + r.bonus,
        stamina: 5,
        cooldown: u32::from(r.cooldown),
        ..basic
    };
    let enemy_strike = MeleeSkill {
        id: enemy_skill_id,
        reach_mm: 500,
        damage: r.enemy_damage,
        stamina: 0,
        cooldown: 45,
        ..basic
    };
    CombatSession::start_adventure(
        map,
        zone,
        vec![player, enemy],
        vec![basic, shot, ultimate, enemy_strike],
        None,
        setup,
        rules,
    )
}
