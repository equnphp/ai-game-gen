//! 共享绑定只在首次进入某档时生成。场景中最后一名角色离开后，弱引用不阻止释放。
use super::*;
use std::sync::{Arc, Mutex, Weak};
type Parts = [scene::Shape; 24];
use crate::viewport::skinning::DetailLevel as Level;
fn build(tier: u8, profile: usize) -> Level {
    let mut meshes: [Mesh; 24] = Default::default();
    uniform(&mut meshes);
    let [skin, dark, eyes] = &mut meshes[3..6] else {
        unreachable!()
    };
    face(skin, dark, eyes);
    limbs(&mut meshes, 0);
    limbs(&mut meshes, 1);
    (meshes[12], meshes[13]) = rifle("sentinel-mp5");
    let shapes: Parts = std::array::from_fn(|i| {
        let mut mesh = std::mem::take(&mut meshes[i]);
        match tier {
            2 => detail::refine(i, &mut mesh),
            0 => detail::simplify(i, &mut mesh),
            _ => {}
        }
        // 各精度按同一体型重塑；绑定后不再修改网格，装备仍为实例所有。
        physique::shape(i, ["balanced", "lean", "heavy"][profile], &mut mesh);
        shape(i, mesh)
    });
    Level {
        build: profile,
        tier,
        shapes: Vec::from(shapes),
    }
}

fn acquire(tier: u8, profile: usize) -> Arc<Level> {
    static POOL: [Mutex<Weak<Level>>; 9] = [const { Mutex::new(Weak::new()) }; 9];
    let mut pool = POOL[tier as usize + 3 * profile]
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(active) = pool.upgrade() {
        return active;
    }
    let next = Arc::new(build(tier, profile));
    *pool = Arc::downgrade(&next);
    next
}
fn choose(current: u8, distance: f32) -> u8 {
    // 不在单个分界线反复拆装网格。视点使用玩家位置，与敌人的注视目标分开。
    if !distance.is_finite() {
        return current;
    }
    if distance < 6. || current == 2 && distance < 8. {
        2
    } else if distance > 19. || current == 0 && distance > 16. {
        0
    } else {
        1
    }
}
pub(super) fn initial() -> Parts {
    let level = acquire(1, 0);
    let mut shapes: Parts = std::array::from_fn(|i| level.shapes[i].clone());
    if let scene::Shape::Skinned { skin } = &mut shapes[0] {
        skin.resident = Some(level)
    }
    shapes
}
pub(in crate::viewport::fps) fn select(scene: &mut scene::Scene, slot: usize, distance: f32) {
    select_build(scene, slot, distance, 0)
}
pub(in crate::viewport::fps) fn select_build(
    scene: &mut scene::Scene,
    slot: usize,
    distance: f32,
    profile: usize,
) {
    let Some(body) = scene.objects.get_mut(slot..slot.saturating_add(24)) else {
        return;
    };
    let scene::Shape::Skinned { skin } = &mut body[0].shape else {
        return;
    };
    let Some(active) = &skin.resident else { return };
    let tier = choose(active.tier, distance);
    if tier == active.tier && active.build == profile {
        return;
    }
    let target = acquire(tier, profile);
    let hem = skin.hem.take();
    for (i, o) in body.iter_mut().enumerate() {
        // 装备、身份、拾取槽和玩法状态不跟随画质档重置。
        if !matches!(i, 12 | 13) {
            o.shape = target.shapes[i].clone();
        }
    }
    if let scene::Shape::Skinned { skin } = &mut body[0].shape {
        skin.hem = hem;
        skin.resident = Some(target);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transitions_do_not_change_hit_zones_or_equipment() {
        let mut scene = scene::Scene::default();
        let outfit = Outfit::read(&serde_json::json!({"outfit":"human_urban"}));
        let first = spawn(&mut scene, "actor", outfit);
        equip(&mut scene.objects, "ak47");
        let gun = scene.objects[13].shape.clone();
        for (d, expected) in [
            (3., 2),
            (6.5, 2),
            (9., 1),
            (30., 0),
            (17., 0),
            (12., 1),
            (3., 2),
        ] {
            select(&mut scene, first, d);
            let scene::Shape::Skinned { skin } = &scene.objects[0].shape else {
                panic!()
            };
            assert!(skin.hem.is_some());
            assert_eq!(skin.resident.as_ref().unwrap().tier, expected);
            assert_eq!(scene.objects[13].shape, gun);
            for (i, o) in scene.objects.iter().enumerate() {
                assert_eq!(o.id, "actor");
                assert!(o.pickable && zone(i).is_some());
                assert!(o.shape.mesh().unwrap().is_valid());
            }
        }
    }
}
