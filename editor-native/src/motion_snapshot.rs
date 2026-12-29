//! 普通地图的固定版本通行与事件执行。只接 Core 的快照回读，不签发运行或导出票据。
use crate::{
    core_host::CoreHost,
    map_adoption::{MOTION_CATALOG, check_catalog},
    request,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

// 独立创作的分区冒险只消费经过校验的参数，不冒充 Core 作者地图。
#[cfg(any(target_os = "android", test))]
#[path = "motion/adventure_book.rs"]
pub(crate) mod adventure_book;
#[cfg(any(target_os = "android", test))]
#[path = "motion/play_book.rs"]
pub(crate) mod play_book;
#[path = "motion/encounter.rs"]
mod encounter;
#[cfg(test)]
#[path = "motion/encounter_tests.rs"]
mod encounter_tests;
#[path = "motion/recipe.rs"]
pub mod recipe;
#[path = "motion/region_graph.rs"]
mod region_graph;
#[cfg(test)]
#[path = "motion/region_return_tests.rs"]
mod region_return_tests;
#[cfg(test)]
#[path = "motion/world_tests.rs"]
mod world_tests;
pub(crate) fn adventure_id(n: u8) -> Uuid {
    Uuid::from_u128(0xc4e10d57_6c34_4a93_83cf_ad59212b2600 + u128::from(n))
}

// 单区战斗的成长、装备与战利品只在本局生效，不共用单人存档。
#[path = "motion/skill_tree.rs"]
mod skill_tree;
#[path = "motion/status_rules.rs"]
mod status_rules;
pub use skill_tree::{LearnError, SkillNode, SkillTree};
pub use status_rules::{ActiveEffect, EffectDef, EffectKind};
#[path = "motion/growth.rs"]
mod growth;
#[path = "motion/item_catalog.rs"]
mod item_catalog;
#[path = "motion/stack_slots.rs"]
mod stack_slots;
pub use growth::{GrowthTable, LevelStep, StatBonus};
pub use item_catalog::{GearSlot, ItemDef, ItemKind};
#[path = "motion/combat_skill.rs"]
mod combat_skill;
#[path = "motion/combat_stats.rs"]
mod combat_stats;
#[path = "motion/melee_shape.rs"]
mod melee_shape;
pub use combat_skill::{MeleeSkill, StrikePhase};
pub use combat_stats::CombatStats;
#[path = "motion/crowd.rs"]
mod crowd;
#[path = "motion/passage.rs"]
mod passage;
#[path = "motion/patrol.rs"]
mod patrol;
pub use crowd::{
    AdventureFrame, AdventureRules, AdventureSlot, AdventureWorld, CharacterKit, CharacterState,
    CombatCommand, CombatContact, CombatEvent, CombatFrame, CombatOrder, CombatRefusal,
    CombatSession, Combatant, CrowdActorFrame, CrowdBehavior, CrowdCommand, CrowdFrame,
    CrowdMember, CrowdSession, CrowdStatus, CrowdToken, DefeatReceipt, DefeatReward, EffectLink,
    EffectTrigger, EnemyBrain, FighterFrame, GearRule, GroundDrop, InventoryOrder,
    InventoryReceipt, ItemError, ItemGrant, ItemStack, KnockbackBlock, NarrowPassage, PartyGoal,
    PartyState, PassagePermit, ProgressFrame, ProgressionSetup, Projectile, ProjectileSpec,
    ReceiptId, SkillBehavior, StackId, StackMode, StatusInstance, StrikeFrame,
};
pub use patrol::{Patrol, PatrolPhase};
#[cfg(test)]
#[path = "motion/ability_enemy_tests.rs"]
mod ability_enemy_tests;
#[cfg(test)]
#[path = "motion/ability_projectile_tests.rs"]
mod ability_projectile_tests;
#[cfg(test)]
#[path = "motion/ability_save_tests.rs"]
mod ability_save_tests;
#[cfg(test)]
#[path = "motion/ability_status_tests.rs"]
mod ability_status_tests;
#[cfg(test)]
#[path = "motion/ability_tree_tests.rs"]
mod ability_tree_tests;
#[cfg(test)]
#[path = "motion/combat_action_tests.rs"]
mod combat_action_tests;
#[cfg(test)]
#[path = "motion/combat_defense_tests.rs"]
mod combat_defense_tests;
#[cfg(test)]
#[path = "motion/combat_fixture.rs"]
mod combat_fixture;
#[cfg(test)]
#[path = "motion/combat_preview_tests.rs"]
mod combat_preview_tests;
#[cfg(test)]
#[path = "motion/combat_world_tests.rs"]
mod combat_world_tests;
#[cfg(test)]
#[path = "motion/crowd_control_tests.rs"]
mod crowd_control_tests;
#[cfg(test)]
#[path = "motion/crowd_route_tests.rs"]
mod crowd_route_tests;
#[cfg(test)]
#[path = "motion/guard_tests.rs"]
mod guard_tests;
#[cfg(test)]
#[path = "motion/kit_bag_tests.rs"]
mod kit_bag_tests;
#[cfg(test)]
#[path = "motion/kit_credit_tests.rs"]
mod kit_credit_tests;
#[cfg(test)]
#[path = "motion/kit_play_tests.rs"]
mod kit_play_tests;

#[path = "motion/effects.rs"]
mod effects;
#[path = "motion/events.rs"]
mod events;
#[path = "motion/playback.rs"]
mod playback;
pub use effects::{Action, Effect};
pub use events::Event;
pub use playback::{
    Frame, NavStatus, NavigationOptions, NavigationReport, Playback, RespawnTarget, Token,
};
#[path = "motion/slot_store.rs"]
mod slot_store;
#[cfg(test)]
use playback::PlayerSlot;
#[cfg(test)]
#[path = "motion/event_rollback_tests.rs"]
mod event_rollback_tests;
#[cfg(test)]
#[path = "motion/gate_tests.rs"]
mod gate_tests;
// 仅在显式开发档或本单元自测里装入玩家编译器与读取器，不改变正式宿主的装载协议。
#[cfg(test)]
#[path = "motion/order_cost_tests.rs"]
mod order_cost_tests;
#[cfg(test)]
#[path = "motion/order_tests.rs"]
mod order_tests;
#[cfg(any(
    test,
    all(
        feature = "motion-player-dev",
        target_os = "android",
        target_arch = "aarch64"
    )
))]
#[path = "motion/player.rs"]
pub mod player;
#[cfg(any(
    test,
    all(
        feature = "motion-player-dev",
        target_os = "android",
        target_arch = "aarch64"
    )
))]
#[path = "motion/player_space.rs"]
mod player_space;
#[cfg(test)]
#[path = "motion/player_space_tests.rs"]
mod player_space_tests;
#[path = "motion/projection.rs"]
mod projection;
#[cfg(test)]
#[path = "motion/readback_tests.rs"]
mod readback_tests;
#[cfg(test)]
#[path = "motion/replay_guard_tests.rs"]
mod replay_guard_tests;
#[cfg(test)]
#[path = "motion/response_tests.rs"]
mod response_tests;
#[cfg(test)]
#[path = "motion/resume_tests.rs"]
mod resume_tests;
#[cfg(test)]
#[path = "motion/rpg_tests.rs"]
mod rpg_tests;
#[path = "motion/terrain.rs"]
mod terrain;
#[cfg(test)]
#[path = "motion/terrain_player_tests.rs"]
mod terrain_player_tests;
pub use projection::adventure_map::Atlas;
pub use projection::{ActorSpace, StaticMap};

const INVALID: &str = "MOVE_SNAPSHOT_MISMATCH";
const MISSING: &str = "MOVE_CAPABILITY_MISSING";
const REF_KEYS: [&str; 6] = [
    "snapshotId",
    "projectId",
    "branchId",
    "headRevision",
    "manifestHash",
    "schemaCatalogHash",
];

fn identity(value: &Value) -> Result<&str, &'static str> {
    let s = value.as_str().ok_or(INVALID)?;
    let uuid = Uuid::parse_str(s).map_err(|_| INVALID)?;
    if uuid.get_version_num() != 4 || uuid.to_string() != s {
        return Err(INVALID);
    }
    Ok(s)
}

fn digest(value: &Value) -> Result<String, &'static str> {
    let mut ordered = value.clone();
    ordered.sort_all_objects();
    let bytes = serde_json::to_vec(&ordered).map_err(|_| INVALID)?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

/// 在工作线程读取已经选定的快照。另持有短期预览租约，不释放调用者的租约。
pub fn read_preview(
    host: &mut CoreHost,
    selected: &Value,
    entry: &str,
) -> Result<StaticMap, String> {
    read_retained(host, selected, entry, "preview")
}

// 预览与导出各自持有和释放租约。只允许本模块两个固定用途的调用方进入。
fn read_retained(
    host: &mut CoreHost,
    selected: &Value,
    entry: &str,
    purpose: &str,
) -> Result<StaticMap, String> {
    let project = identity(&selected["projectId"])?;
    check_catalog(host, project, &json!(MOTION_CATALOG))?;
    with_retain(selected, entry, purpose, |op, params| {
        request(host, op, Some(project), None, params)
    })
}

// 操作全部绑定同一个被选中的 snapshotId。只有确认本次读者释放成功后才返回候选。
fn with_retain(
    selected: &Value,
    entry: &str,
    purpose: &str,
    mut call: impl FnMut(&str, Value) -> Result<Value, String>,
) -> Result<StaticMap, String> {
    if !matches!(purpose, "preview" | "game_export") {
        return Err(INVALID.into());
    }
    let snapshot = identity(&selected["snapshotId"])?;
    let lock = call(
        "snapshot.retain",
        json!({"snapshotId":snapshot,"purpose":purpose}),
    )?;
    let consumer = identity(&lock["consumerId"])?;
    let result = read_locked(selected, &lock, entry, |id| {
        call(
            "document.read",
            json!({"documentId":id,"snapshotId":snapshot}),
        )
    });
    // 正文读取或投影出错也必须释放本次 retain，不能把失联的租约报作完成。
    let released = call("snapshot.release", json!({"consumerId":consumer}))?;
    if released["released"] != true {
        return Err(if purpose == "preview" {
            "MOVE_PREVIEW_RELEASE_FAILED"
        } else {
            "MOVE_EXPORT_RELEASE_FAILED"
        }
        .into());
    }
    result
}

fn read_locked(
    selected: &Value,
    lock: &Value,
    entry: &str,
    mut read: impl FnMut(&str) -> Result<Value, String>,
) -> Result<StaticMap, String> {
    if lock["manifestFormat"] != 2
        || lock["schemaCatalogHash"] != MOTION_CATALOG
        || REF_KEYS.iter().any(|k| lock[*k] != selected[*k])
    {
        return Err(INVALID.into());
    }
    for key in ["projectId", "branchId", "snapshotId"] {
        identity(&lock[key])?;
    }
    let rev = lock["headRevision"].as_str().ok_or(INVALID)?;
    if !rev.parse::<u64>().is_ok_and(|n| n.to_string() == rev)
        || !lock["manifestHash"]
            .as_str()
            .and_then(|s| s.strip_prefix("sha256:"))
            .is_some_and(|h| {
                h.len() == 64
                    && h.bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
    {
        return Err(INVALID.into());
    }

    // 只从当前快照的原件发现依赖。压入队列前核对 ID，拒绝跨修订、混入其它正文或重复引用。
    let mut queue = vec![(entry.to_owned(), "motion.space")];
    let mut docs = BTreeMap::new();
    let mut total = 0usize;
    while let Some((id, kind)) = queue.pop() {
        if docs.contains_key(&id) {
            return Err(INVALID.into());
        }
        identity(&json!(id))?;
        let row = read(&id)?;
        if row["documentId"] != id
            || row["revision"] != rev
            || row["schemaVersion"] != 1
            || row["kind"] != kind
            || !row["body"].is_object()
        {
            return Err(INVALID.into());
        }
        identity(&row["versionId"])?;
        let body = &row["body"];
        // 单次诊断不跨过原 Core 文档预算。对非整数浮点写法不能复原原文时保守拒绝。
        let bytes = serde_json::to_vec(body).map_err(|_| INVALID)?;
        total = total.checked_add(bytes.len()).ok_or(MISSING)?;
        if bytes.len() > 1_048_576 || total > 32 * 1_048_576 {
            return Err(MISSING.into());
        }
        if row["contentHash"] != digest(body)? {
            return Err(INVALID.into());
        }
        match kind {
            "motion.space" => {
                for zone in body["zones"].as_object().ok_or(INVALID)?.values() {
                    queue.push((identity(&zone["map"]["id"])?.to_owned(), "map.definition"));
                }
            }
            "map.definition" => {
                queue.push((
                    identity(&body["navigation"]["id"])?.to_owned(),
                    "map.navigation",
                ));
                for chunk in body["chunks"].as_array().ok_or(INVALID)? {
                    queue.push((identity(&chunk["id"])?.to_owned(), "map.chunk"));
                }
            }
            _ => {}
        }
        docs.insert(id, row);
    }
    let mut snapshot_ref = json!({});
    for k in REF_KEYS {
        snapshot_ref[k] = lock[k].clone();
    }
    let mut documents = Vec::with_capacity(docs.len());
    for row in docs.values() {
        let mut source = json!({});
        for k in [
            "documentId",
            "kind",
            "schemaVersion",
            "versionId",
            "contentHash",
        ] {
            source[k] = row[k].clone();
        }
        documents.push(source);
    }
    let hash = digest(
        &json!({"snapshotRef":snapshot_ref,"entryDocumentId":entry,"documents":documents,"assets":[]}),
    )?;
    let borrowed = docs.iter().map(|(id, doc)| (id.as_str(), doc)).collect();
    Ok(projection::build(hash, entry, &borrowed)?)
}
