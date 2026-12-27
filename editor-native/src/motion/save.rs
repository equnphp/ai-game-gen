//! 已核玩家投影的私有存档。封印用于发现损坏，不能替代宿主的安装与授权校验。
use super::super::{digest, events::Contacts, identity, projection::center, slot_store::SlotStore};
use super::{Action, Frame, Playback, StaticMap};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use uuid::Uuid;

#[cfg(test)]
#[path = "save_tests.rs"]
mod save_tests;

const INVALID: &str = "MOVE_SAVE_INVALID";
type Result<T> = std::result::Result<T, &'static str>;

fn canonical<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    let mut value = serde_json::to_value(v).map_err(|_| INVALID)?;
    value.sort_all_objects();
    serde_json::to_vec(&value).map_err(|_| INVALID)
}

fn hash<T: Serialize>(v: &T) -> Result<String> {
    digest(&serde_json::to_value(v).map_err(|_| INVALID)?).map_err(|_| INVALID)
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Domain {
    save_format: String,
    entry_document_id: String,
    projection_hash: String,
    rules_hash: String,
    actor_id: String,
    local_slot_id: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Transition {
    run_id: String,
    tick: u64,
    actor_id: String,
    from_zone_id: String,
    to_zone_id: String,
    arrival_id: String,
    transition_id: String,
}

impl Transition {
    pub(super) fn new(f: &Frame, to: &str, arrival: &str) -> Result<Self> {
        let mut receipt = Self {
            run_id: f.run_id.to_string(),
            tick: f.tick,
            actor_id: f.actor_id.clone(),
            from_zone_id: f.zone_id.clone(),
            to_zone_id: to.into(),
            arrival_id: arrival.into(),
            transition_id: String::new(),
        };
        receipt.transition_id = receipt.id()?;
        Ok(receipt)
    }

    fn id(&self) -> Result<String> {
        digest(
            &json!({"runId":self.run_id,"tick":self.tick,"actorId":self.actor_id,
            "fromZoneId":self.from_zone_id,"toZoneId":self.to_zone_id,"arrivalId":self.arrival_id}),
        )
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Control {
    Idle,
    Manual,
    Automatic,
    Paused,
    Completed,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Saved {
    run_id: String,
    tick: u64,
    generation: u64,
    actor_id: String,
    zone_id: String,
    plane_id: String,
    position_bits: [u64; 2],
    velocity_bits: [u64; 2],
    heading_bits: u64,
    control: Control,
    opened: BTreeSet<String>,
    deferred: BTreeSet<String>,
    checkpoint: Option<String>,
    completed: bool,
    consumed_once: BTreeSet<String>,
    consumed_entries: BTreeMap<String, u64>,
    contact_epochs: BTreeMap<String, u64>,
    active_contacts: BTreeSet<String>,
    last_transition: Option<Transition>,
}

impl Saved {
    fn capture(p: &Playback) -> Self {
        let f = &p.frame;
        let s = &p.state;
        let (consumed_once, consumed_entries) = s.effects.saved_flows();
        Self {
            run_id: f.run_id.to_string(),
            tick: f.tick,
            generation: f.generation,
            actor_id: f.actor_id.clone(),
            zone_id: f.zone_id.clone(),
            plane_id: f.plane_id.clone(),
            position_bits: f.position.map(f64::to_bits),
            velocity_bits: f.velocity.map(f64::to_bits),
            heading_bits: f.heading.to_bits(),
            control: if f.completed {
                Control::Completed
            } else if p.paused {
                Control::Paused
            } else if s.manual {
                Control::Manual
            } else if s.automatic() {
                Control::Automatic
            } else {
                Control::Idle
            },
            opened: f.opened.clone(),
            deferred: f.deferred.clone(),
            checkpoint: f.checkpoint.clone(),
            completed: f.completed,
            consumed_once,
            consumed_entries,
            contact_epochs: s.contacts.epochs.clone(),
            active_contacts: s.contacts.active.clone(),
            last_transition: s.last_transition.clone(),
        }
    }

    fn restore(self, map: &StaticMap, actor: &str) -> Result<Playback> {
        let position = self.position_bits.map(f64::from_bits);
        let velocity = self.velocity_bits.map(f64::from_bits);
        let heading = f64::from_bits(self.heading_bits);
        let run = Uuid::parse_str(&self.run_id).map_err(|_| INVALID)?;
        if run.get_version_num() != 4
            || run.get_variant() != uuid::Variant::RFC4122
            || run.to_string() != self.run_id
            || self.actor_id != actor
            || self.tick == 0
            || self.generation == 0
            || self.generation - 1 > self.tick
            || !position.into_iter().all(f64::is_finite)
            || !heading.is_finite()
            || heading.abs() > std::f64::consts::PI
            || self.completed != (self.control == Control::Completed)
            || (self.completed && velocity != [0.; 2])
            || !self.deferred.is_subset(&self.opened)
            || self
                .opened
                .iter()
                .any(|id| map.body["shapes"][id]["role"] != "gate")
        {
            return Err(INVALID);
        }

        // 即使文件摘要一致，也须用本代的门、地形和角色体积重新计算可站立性。
        let mut p = map.start(actor)?;
        if p.zones
            .get(&self.zone_id)
            .is_none_or(|s| s.plane != self.plane_id)
        {
            return Err(INVALID);
        }
        let target = map.at_foot(actor, &self.zone_id, position, &self.opened)?;
        let mut body = target.detached().map_err(|_| INVALID)?;
        body.resume_motion(velocity, self.tick)
            .map_err(|_| INVALID)?;
        let contacts = Contacts {
            epochs: self.contact_epochs,
            active: self.active_contacts,
        };
        contacts.check_saved(&p.zones, &self.zone_id, &self.opened, position, p.radius)?;
        let effects = &mut p.state.effects;
        effects.restore_flows(
            &contacts.epochs,
            &self.consumed_once,
            &self.consumed_entries,
        )?;
        // 只接受本角色已命中流程能产生的门变化。切区结束时，原区的延迟关闭
        // 可以保留到下一有效步，不能按目标区的脚点提前关闭。
        let operated = |id: &str, value: bool| {
            effects.applied().any(|(_,action)| {
            matches!(action, Action::SetOpen { gate_id, open } if gate_id==id && *open==value)
        })
        };
        if self.deferred.iter().any(|id| !operated(id, false))
            || self
                .opened
                .symmetric_difference(&p.frame.opened)
                .any(|id| self.generation == 1 || !operated(id, self.opened.contains(id)))
        {
            return Err(INVALID);
        }
        if effects
            .applied()
            .any(|(_, a)| matches!(a, Action::Complete))
            != self.completed
        {
            return Err(INVALID);
        }

        if let Some(id) = &self.checkpoint {
            let anchor = &map.body["anchors"][id];
            if anchor["role"] != "checkpoint"
                || !effects
                    .applied()
                    .any(|(_, a)| matches!(a, Action::Checkpoint(key) if key == id))
            {
                return Err(INVALID);
            }
            // 历史检查点证明的是曾到达过。只忽略可开合的门，不能把当前角色
            // 挪到锚点或改变实际开门集合；真正重生还须按届时的动态几何重新核对。
            let all_gates = map.body["shapes"]
                .as_object()
                .ok_or(INVALID)?
                .iter()
                .filter(|(_, v)| v["role"] == "gate")
                .map(|(key, _)| key.clone())
                .collect();
            map.at_foot(
                actor,
                identity(&anchor["zoneId"])?,
                center(anchor)?.map(f64::from),
                &all_gates,
            )?;
        } else if effects
            .applied()
            .any(|(_, a)| matches!(a, Action::Checkpoint(_)))
        {
            return Err(INVALID);
        }
        if let Some(t) = &self.last_transition {
            if t.tick == 0
                || t.tick > self.tick
                || self.generation < 2
                || t.run_id != self.run_id
                || t.actor_id != actor
                || t.to_zone_id != self.zone_id
                || t.from_zone_id == self.zone_id
                || t.transition_id != t.id()?
                || map.body["anchors"][&t.arrival_id]["zoneId"] != self.zone_id
                || !effects.applied().any(|(source, a)| {
                    map.body["shapes"][source]["zoneId"] == t.from_zone_id
                        && matches!(a, Action::Transfer(id) if id == &t.arrival_id)
                })
            {
                return Err(INVALID);
            }
            if t.tick == self.tick {
                let anchor = map.at_anchor(actor, &t.arrival_id, &self.opened)?;
                if position != anchor.spawn()
                    || velocity != [0.; 2]
                    || heading != super::anchor_heading(map, &t.arrival_id)?
                {
                    return Err(INVALID);
                }
            }
        } else if self.zone_id != p.frame.zone_id
            || effects
                .applied()
                .any(|(_, a)| matches!(a, Action::Transfer(_)))
        {
            return Err(INVALID);
        }
        // 新实例没有输入、事件队列或未完成动作。恢复速度后仅按新指令前进，否则正常制动。
        p.state.body = body;
        p.state.ids = target.blockers().into();
        p.state.contacts = contacts;
        p.state.last_transition = self.last_transition;
        // 载入和恢复游戏是两个动作。触控重新获焦前即使收到定时步也不能移动。
        p.paused = !self.completed;
        p.frame = Frame {
            run_id: run,
            tick: self.tick,
            zone_id: self.zone_id,
            plane_id: self.plane_id,
            actor_id: self.actor_id,
            generation: self.generation,
            position,
            heading,
            velocity,
            events: Vec::new(),
            effects: Vec::new(),
            opened: self.opened,
            deferred: self.deferred,
            checkpoint: self.checkpoint,
            completed: self.completed,
            slide_exhausted: false,
        };
        Ok(p)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    generation: u64,
    domain: Domain,
    state: Saved,
    state_hash: String,
    seal: String,
}

impl Record {
    fn seal(&mut self) -> Result<()> {
        self.state_hash = hash(&self.state)?;
        self.seal = self.expected_seal()?;
        Ok(())
    }
    fn expected_seal(&self) -> Result<String> {
        digest(
            &json!({"generation":self.generation,"domain":self.domain,"stateHash":self.state_hash}),
        )
    }
}

// 只有读取当前域成功后才准开始写入。写入结果未知时必须重新选择有效代。
enum Access {
    Unread,
    Vacant,
    Bound { generation: u64, instance: Uuid },
}

pub struct PlayerSlot {
    map: StaticMap,
    domain: Domain,
    store: SlotStore,
    access: Access,
}

impl PlayerSlot {
    /// 仅供独立玩家宿主传入已核构建与投影身份。调用方持有应用私有根和已登记的槽 ID。
    /// 不接受创作者路径，不将预览票据转换成玩家身份。
    pub(crate) fn open(
        map: &StaticMap,
        actor: &str,
        root: &Path,
        slot: &str,
        projection: &str,
        rules: &str,
        capabilities: &[String],
    ) -> Result<Self> {
        if map.player_hash(rules, capabilities)? != projection {
            return Err(INVALID);
        }
        Self::bind(
            map,
            actor,
            root,
            slot,
            projection,
            rules,
            "gg-motion-save/2",
        )
    }

    fn bind(
        map: &StaticMap,
        actor: &str,
        root: &Path,
        slot: &str,
        projection: &str,
        rules: &str,
        format: &str,
    ) -> Result<Self> {
        let valid_hash = |s: &str| {
            s.strip_prefix("sha256:").is_some_and(|hex| {
                hex.len() == 64
                    && hex
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            })
        };
        let id = Uuid::parse_str(slot).map_err(|_| INVALID)?;
        if id.get_version_num() != 4
            || id.get_variant() != uuid::Variant::RFC4122
            || id.to_string() != slot
            || !valid_hash(projection)
            || !valid_hash(rules)
            || !map.actor_ids().any(|s| s == actor)
        {
            return Err(INVALID);
        }
        let domain = Domain {
            save_format: format.into(),
            entry_document_id: map.entry.clone(),
            projection_hash: projection.into(),
            rules_hash: rules.into(),
            actor_id: actor.into(),
            local_slot_id: slot.into(),
        };
        let key = hash(&domain)?;
        let store = SlotStore::open(root, &key[7..])?;
        Ok(Self {
            map: map.clone(),
            domain,
            store,
            access: Access::Unread,
        })
    }

    /// 运行数据和存档必须来自同一个能力集合。开发回执只能进入隔离测试域。
    #[cfg(any(
        test,
        all(
            feature = "motion-player-dev",
            target_os = "android",
            target_arch = "aarch64"
        )
    ))]
    pub(in crate::motion_snapshot) fn for_test_projection(
        map: &StaticMap,
        actor: &str,
        root: &Path,
        slot: &str,
        projection: &str,
        rules: &str,
        capabilities: &[String],
    ) -> Result<Self> {
        if !capabilities.iter().any(|c| c == "motion.save.v2")
            || map.player_hash(rules, capabilities)? != projection
        {
            return Err(INVALID);
        }
        Self::bind(
            map,
            actor,
            root,
            slot,
            projection,
            rules,
            "gg-motion-save-test/2",
        )
    }

    #[cfg(test)]
    pub(crate) fn for_test(map: &StaticMap, actor: &str, root: &Path, slot: &str) -> Result<Self> {
        use sha2::{Digest, Sha256};
        // 独立测试域只绑定本次真实快照和编入测试的运动源码，不生成发行安装身份。

        let mut inputs = Sha256::new();
        for source in [
            include_str!("mod.rs"),
            include_str!("geometry.rs"),
            include_str!("approach.rs"),
            include_str!("orders.rs"),
            include_str!("travel_cost.rs"),
            include_str!("plan.rs"),
            include_str!("controller.rs"),
            include_str!("sensing.rs"),
            include_str!("playback.rs"),
            include_str!("projection.rs"),
            include_str!("blocks.rs"),
            include_str!("terrain.rs"),
            include_str!("effects.rs"),
            include_str!("events.rs"),
            include_str!("slot_store.rs"),
            include_str!("save.rs"),
        ] {
            inputs.update((source.len() as u64).to_le_bytes());
            inputs.update(source.as_bytes());
        }
        let rules = format!("sha256:{:x}", inputs.finalize());
        // 测试域不声明任何发布能力，块摘要仍来自与独立玩家共用的规范投影。
        let projection = map.player_hash(&rules, &[])?;
        Self::bind(
            map,
            actor,
            root,
            slot,
            &projection,
            &rules,
            "gg-motion-save-test/2",
        )
    }

    fn decode(&self, parity: usize, bytes: &[u8]) -> Result<(u64, Playback)> {
        let record: Record = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        if record.generation == 0
            || (record.generation % 2) as usize != parity
            || record.domain != self.domain
            || record.state_hash != hash(&record.state)?
            || record.seal != record.expected_seal()?
            || canonical(&record)? != bytes
        {
            return Err(INVALID);
        }
        let play = record
            .state
            .restore(&self.map, &self.domain.actor_id)
            .map_err(|_| INVALID)?;
        Ok((record.generation, play))
    }

    pub fn resume(&mut self) -> Result<Option<Playback>> {
        self.access = Access::Unread;
        let mut best: Option<(u64, Playback)> = None;
        let mut found = false;
        for parity in 0..=1 {
            if let Some(bytes) = self.store.read(parity)? {
                found = true;
                // 仅损坏的内容可回退；读取失败不能推断另一个槽为空。
                if let Ok((generation, play)) = self.decode(parity, &bytes)
                    && best.as_ref().is_none_or(|(n, _)| generation > *n)
                {
                    best = Some((generation, play));
                }
            }
        }
        if let Some((generation, play)) = best {
            self.access = Access::Bound {
                generation,
                instance: play.instance,
            };
            return Ok(Some(play));
        }
        if found {
            return Err(INVALID);
        }
        self.access = Access::Vacant;
        Ok(None)
    }

    pub fn start_new(&mut self) -> Result<Playback> {
        if !matches!(self.access, Access::Vacant) {
            return Err(INVALID);
        }
        let play = self.map.start(&self.domain.actor_id)?;
        self.access = Access::Bound {
            generation: 0,
            instance: play.instance,
        };
        Ok(play)
    }

    pub fn save(&mut self, p: &Playback) -> Result<u64> {
        let Access::Bound {
            generation,
            instance,
        } = self.access
        else {
            return Err(INVALID);
        };
        // 即使角色、运行 ID 和 tick 均相同，也不能把试玩或上次载入的旧实例写回本槽。
        if p.instance != instance || p.frame.tick == 0 {
            return Err(INVALID);
        }
        let next = generation.checked_add(1).ok_or(INVALID)?;
        let parity = (next % 2) as usize;
        let mut record = Record {
            generation: next,
            domain: self.domain.clone(),
            state: Saved::capture(p),
            state_hash: String::new(),
            seal: String::new(),
        };
        record.seal()?;
        let bytes = canonical(&record)?;
        // 在写入非活动槽前验证本次候选确实可重开，不能把潜在坏档提升为当前进度。
        self.decode(parity, &bytes)?;
        // 回退可以忽略另一份外来档，但不准在修复本域时覆盖仍能识别的其它域或旧格式。
        if let Some(prior) = self.store.read(parity)?
            && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&prior)
            && let Some(domain) = value.get("domain")
            && domain != &json!(self.domain)
        {
            return Err(INVALID);
        }
        self.access = Access::Unread;
        self.store.replace(parity, &bytes)?;
        if self.store.read(parity)?.as_deref() != Some(bytes.as_slice()) {
            return Err("MOVE_SAVE_STORAGE");
        }
        self.access = Access::Bound {
            generation: next,
            instance,
        };
        Ok(next)
    }
}
