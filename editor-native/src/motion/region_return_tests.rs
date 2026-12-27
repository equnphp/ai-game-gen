//! 用实际分区会话和私有双槽存档检查回访及身份隔离。
use super::{adventure_id as id, recipe::Recipe, resume_tests::TempRoot, *};

fn command(game: &mut AdventureWorld, order: CombatOrder) {
    game.step(&[CombatCommand { id: id(1), order }]).unwrap();
}

fn walk(game: &mut AdventureWorld, destination: [f64; 2]) {
    command(game, CombatOrder::Move(CrowdBehavior::MoveTo(destination)));
    for _ in 0..700 {
        let frame = game.step(&[]).unwrap();
        let p = frame.movement.members[&id(1)].position;
        if (p[0] - destination[0]).hypot(p[1] - destination[1]) < 80. {
            return;
        }
    }
    panic!(
        "未到达 {destination:?}: {:?}",
        game.frame().movement.members[&id(1)].position
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn living_enemy_damage_survives_leaving_and_reopening() {
    let root = TempRoot::new();
    let mut recipe = Recipe::default();
    // 弱毒和高敌人血量保证本次只造成伤势，不把场景变成已击杀回访。
    recipe.hp = 300;
    recipe.enemy_hp = 90;
    recipe.damage = 8;
    recipe.poison = 1;
    recipe.stacks = 1;
    recipe.aggro = 2500;
    recipe.enemy_damage = 2;
    let identity = "return-project/branch-main/revision-1";
    let mut game = AdventureWorld::open(Some(&root.0), identity, &recipe).unwrap();
    command(&mut game, CombatOrder::Learn(id(91)));
    command(
        &mut game,
        CombatOrder::Strike {
            skill: id(91),
            target: id(2),
            heading: std::f64::consts::FRAC_PI_2,
        },
    );
    assert!(!game.frame().adventure.projectiles.is_empty());
    let before = game.frame().clone();
    assert_eq!(
        game.checkpoint(Some(1)),
        Err("ADVENTURE_PROJECTILE_PENDING")
    );
    assert_eq!(game.frame(), &before, "飞行中的弹体不能被跨区操作吞掉");
    assert_eq!((game.active(), game.generation()), (0, 0));

    for _ in 0..100 {
        game.step(&[]).unwrap();
        if game.frame().fighters[&id(2)].hp < recipe.enemy_hp {
            break;
        }
    }
    assert!(
        game.frame().fighters[&id(2)].hp < recipe.enemy_hp,
        "弹体必须真实命中"
    );
    // 下侧通路离守卫只有两米，进入警戒圈后守卫会一路追到出口。沿上侧绕开 2.5 米视野。
    walk(&mut game, [2500., 1500.]);
    walk(&mut game, [10500., 1500.]);
    walk(&mut game, [10500., 4500.]);
    let mut saved_hp = None;
    for _ in 0..1000 {
        let hp = game.frame().fighters[&id(2)].hp;
        assert!(hp > 0 && hp < recipe.enemy_hp, "离区时敌人必须受伤且存活");
        match game.checkpoint(Some(1)) {
            Ok(()) => {
                saved_hp = Some(hp);
                break;
            }
            Err(
                "ADVENTURE_EFFECT_PENDING" | "ADVENTURE_IN_COMBAT" | "ADVENTURE_PROJECTILE_PENDING",
            ) => {
                game.step(&[]).unwrap();
            }
            Err(e) => panic!("无法保存受伤敌人: {e}"),
        }
    }
    let saved_hp = saved_hp.expect("脱战并结束效果后应允许离区");
    assert_eq!(game.active(), 1);
    drop(game);

    let mut game = AdventureWorld::open(Some(&root.0), identity, &recipe).unwrap();
    assert_eq!((game.active(), game.generation()), (1, 1));
    game.pause(false);
    walk(&mut game, [1500., 4500.]);
    game.checkpoint(Some(0)).unwrap();
    drop(game);
    let game = AdventureWorld::open(Some(&root.0), identity, &recipe).unwrap();
    assert_eq!((game.active(), game.generation()), (0, 2));
    assert_eq!(game.frame().fighters[&id(2)].hp, saved_hp);
    assert!(game.frame().movement.members.contains_key(&id(2)));
    assert!(
        !game
            .frame()
            .progression
            .as_ref()
            .unwrap()
            .settlements
            .contains_key(&id(2))
    );
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn nonadjacent_destination_cannot_modify_or_commit_current_world() {
    let root = TempRoot::new();
    let mut recipe = Recipe::default();
    recipe.regions.push("第四区".into());
    let mut game = AdventureWorld::open(Some(&root.0), "adjacent-project/main/1", &recipe).unwrap();
    let before = game.frame().clone();
    assert_eq!(game.checkpoint(Some(2)), Err("ADVENTURE_NOT_ADJACENT"));
    assert_eq!((game.active(), game.generation()), (0, 0));
    assert_eq!(game.frame(), &before);
    drop(game);
    let game = AdventureWorld::open(Some(&root.0), "adjacent-project/main/1", &recipe).unwrap();
    assert_eq!((game.active(), game.generation()), (0, 0));
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn caller_project_branch_identities_keep_independent_saved_progress() {
    let root = TempRoot::new();
    let recipe = Recipe::default();
    // 此处验证 World 消费的完整身份隔离；工程身份由调用方生成。
    let identities = [
        "project-a/branch-main/revision-1",
        "project-a/branch-other/revision-1",
        "project-b/branch-main/revision-1",
    ];
    for (index, identity) in identities.iter().enumerate() {
        let mut game = AdventureWorld::open(Some(&root.0), identity, &recipe).unwrap();
        assert_eq!((game.generation(), game.frame().movement.tick), (0, 0));
        for _ in 0..=index {
            game.step(&[]).unwrap();
        }
        game.checkpoint(None).unwrap();
    }
    for (index, identity) in identities.iter().enumerate() {
        let game = AdventureWorld::open(Some(&root.0), identity, &recipe).unwrap();
        assert_eq!(game.generation(), 1);
        assert_eq!(game.frame().movement.tick, index as u64 + 1);
        assert_eq!(game.active(), 0);
    }
}
