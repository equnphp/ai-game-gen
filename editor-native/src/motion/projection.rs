//! 入口区的静态通行版本。只用于固定原件的碰撞和规划诊断，不推断事件已经发生。
use super::{INVALID, MISSING, identity, terrain};
use crate::motion::{Blocker, Controller, Error, Kinematics, Point, Route, Shape, Space};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[path = "adventure_map.rs"]
pub(super) mod adventure_map;
#[path = "blocks.rs"]
mod blocks;
pub(super) fn build_adventure(
    source_hash: String,
    count: usize,
) -> Result<StaticMap, &'static str> {
    adventure_map::build(source_hash, count)
}

struct Zone {
    width: usize,
    height: usize,
    cells: Vec<bool>,
    diagonal: bool,
}

// 只共享只读的固定版本。运行代的门、触发和控制状态都由各自的 Playback 持有。
#[derive(Clone)]
pub struct StaticMap {
    source_hash: String,
    pub(super) entry: String,
    zones: Arc<BTreeMap<String, Zone>>,
    pub(super) body: Arc<Value>,
}

pub struct ActorSpace {
    pub(super) space: Arc<Space>,
    ids: Vec<String>,
    spawn: Point,
    radius: u32,
    params: Kinematics,
    diagonal: bool,
}

impl ActorSpace {
    pub(super) fn detached(&self) -> Result<Controller<'static>, Error> {
        Controller::shared(
            self.space.clone(),
            self.spawn,
            self.radius,
            self.diagonal,
            self.params,
        )
    }
    pub(super) fn blockers(&self) -> &[String] {
        &self.ids
    }
    pub fn controller(&self) -> Result<Controller<'_>, Error> {
        Controller::new(
            &self.space,
            self.spawn,
            self.radius,
            self.diagonal,
            self.params,
        )
    }

    pub fn spawn(&self) -> Point {
        self.spawn
    }
    pub fn radius_mm(&self) -> u32 {
        self.radius
    }
    pub fn collision_space(&self) -> &Space {
        &self.space
    }
    pub fn shape_id(&self, blocker: Blocker) -> Option<&str> {
        let Blocker::Shape(index) = blocker else {
            return None;
        };
        self.ids.get(index).map(String::as_str)
    }
    /// 起点和半径来自本版角色。格心图搜索不足时保留 Limited，不能推断永久封路。
    pub fn plan_from_spawn(&self, goal: Point, budget: usize) -> Result<Route, Error> {
        self.space
            .plan(self.spawn, goal, self.radius, self.diagonal, budget)
    }
}

fn int<T: TryFrom<i64>>(v: &Value) -> Result<T, &'static str> {
    v.as_i64().and_then(|n| T::try_from(n).ok()).ok_or(INVALID)
}
pub(super) fn center(v: &Value) -> Result<[i32; 2], &'static str> {
    Ok([int(&v["xMm"])?, int(&v["zMm"])?])
}

pub(super) fn shape(item: &Value) -> Result<Shape, &'static str> {
    let center = center(item)?;
    match item["kind"].as_str() {
        Some("circle") => Ok(Shape::Circle {
            center,
            radius: int(&item["radiusMm"])?,
        }),
        Some("box") => Ok(Shape::Box {
            center,
            size: [int(&item["widthMm"])?, int(&item["depthMm"])?],
            yaw_mdeg: int(&item["yawMilliDeg"])?,
        }),
        _ => Err(MISSING),
    }
}

impl StaticMap {
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn actor_ids(&self) -> impl Iterator<Item = &str> {
        self.body["actors"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys().map(String::as_str))
    }
    /// 只处理入口区的初始状态。禁用和已开启的门不会挡路，隐形墙仍按响应阻挡。
    pub fn at_spawn(&self, actor_id: &str) -> Result<ActorSpace, &'static str> {
        let spawn = identity(&self.body["actors"][actor_id]["spawnId"])?;
        self.at_anchor(actor_id, spawn, &self.initial_gates()?)
    }

    pub(super) fn initial_gates(&self) -> Result<BTreeSet<String>, &'static str> {
        Ok(self.body["shapes"]
            .as_object()
            .ok_or(INVALID)?
            .iter()
            .filter(|(_, row)| row["role"] == "gate" && row["open"] == true)
            .map(|(id, _)| id.to_owned())
            .collect())
    }

    // 出生、传送与门状态切换共用同一套角色响应筛选，任何入口都不能绕开实体净空。
    pub(super) fn at_anchor(
        &self,
        actor_id: &str,
        anchor_id: &str,
        opened: &BTreeSet<String>,
    ) -> Result<ActorSpace, &'static str> {
        let actor = self.body["actors"].get(actor_id).ok_or(INVALID)?;
        let anchor = self.body["anchors"].get(anchor_id).ok_or(INVALID)?;
        let zone_id = identity(&anchor["zoneId"])?;
        if anchor["role"] == "spawn" {
            if zone_id != self.body["entryZoneId"] || actor["spawnId"] != anchor_id {
                return Err(INVALID);
            }
        } else if anchor["role"] != "arrival" {
            return Err(INVALID);
        }
        self.at_foot(actor_id, zone_id, center(anchor)?.map(f64::from), opened)
    }

    // 读档和出生复用同一套半径、支撑面和阻挡校验，按当前区域重新构建寻路邻接。
    pub(super) fn at_foot(
        &self,
        actor_id: &str,
        zone_id: &str,
        spawn: Point,
        opened: &BTreeSet<String>,
    ) -> Result<ActorSpace, &'static str> {
        let actor = self.body["actors"].get(actor_id).ok_or(INVALID)?;
        let zone = self.zones.get(zone_id).ok_or(INVALID)?;
        let radius = int(&actor["radiusMm"])?;
        if !(50..=2000).contains(&radius) {
            return Err(INVALID);
        }
        let (space, ids) = self.collision(actor_id, zone_id, opened)?;
        if !space.fit(spawn, radius) {
            return Err("MOVE_SPAWN_BLOCKED");
        }
        Ok(ActorSpace {
            space,
            ids,
            spawn,
            radius,
            params: Kinematics {
                speed_mm_s: int(&actor["speedMmPerSec"])?,
                accel_mm_s2: int(&actor["accelMmPerSec2"])?,
                brake_mm_s2: int(&actor["brakeMmPerSec2"])?,
            },
            diagonal: zone.diagonal,
        })
    }

    /// 目标本身仍参与物理碰撞。视线独立消费 blocksSight，不按可见性、名称或角色碰撞类别猜测。
    pub(super) fn sight(
        &self,
        zone_id: &str,
        opened: &BTreeSet<String>,
        target: Option<&str>,
    ) -> Result<Space, &'static str> {
        let zone = self.zones.get(zone_id).ok_or(INVALID)?;
        let mut shapes = Vec::new();
        for (id, item) in self.body["shapes"].as_object().ok_or(INVALID)? {
            if item["zoneId"] != zone_id
                || Some(id.as_str()) == target
                || !item["enabled"].as_bool().ok_or(INVALID)?
                || !item["blocksSight"].as_bool().ok_or(INVALID)?
                || (item["role"] == "gate" && opened.contains(id))
            {
                continue;
            }
            shapes.push(shape(item)?);
        }
        Space::new(zone.width, zone.height, &zone.cells, &shapes).map_err(|_| INVALID)
    }

    pub(super) fn collision(
        &self,
        actor_id: &str,
        entry: &str,
        opened: &BTreeSet<String>,
    ) -> Result<(Arc<Space>, Vec<String>), &'static str> {
        let zone = self.zones.get(entry).ok_or(INVALID)?;
        let mut blocking = BTreeMap::new();
        for (id, item) in self.body["shapes"].as_object().ok_or(INVALID)? {
            if item["zoneId"] != entry || !item["enabled"].as_bool().ok_or(INVALID)? {
                continue;
            }
            let response = item["responses"]
                .get(actor_id)
                .unwrap_or(&item["defaultResponse"]);
            match (item["role"].as_str(), response.as_str()) {
                (Some("sensor"), Some("trigger" | "ignore")) | (Some("decor"), Some("ignore")) => {
                    continue;
                }
                (Some("solid" | "gate"), Some("ignore")) => continue,
                (Some("gate"), Some("block")) if opened.contains(id) => continue,
                (Some("solid" | "gate"), Some("block")) => {
                    blocking.insert(id.clone(), shape(item)?);
                }
                _ => return Err(INVALID),
            }
        }
        // 不能按 JSON 插入顺序改变同一时刻的首个碰撞物。
        let (ids, shapes): (Vec<_>, Vec<_>) = blocking.into_iter().unzip();
        let space =
            Space::new(zone.width, zone.height, &zone.cells, &shapes).map_err(|_| MISSING)?;
        Ok((Arc::new(space), ids))
    }
}

// 玩家输入来自已核定的规范运行块，不再追读 map.definition 或当前工程。
#[cfg(any(
    test,
    all(
        feature = "motion-player-dev",
        target_os = "android",
        target_arch = "aarch64"
    )
))]
pub(super) fn from_player(
    source_hash: &str,
    entry: &str,
    body: Value,
    mut terrain: BTreeMap<String, (usize, usize, Vec<bool>)>,
) -> Result<StaticMap, &'static str> {
    let mut zones = BTreeMap::new();
    for (id, row) in body["zones"].as_object().ok_or(INVALID)? {
        let (width, height, cells) = terrain.remove(id).ok_or(INVALID)?;
        let diagonal = match row["neighbors"].as_u64() {
            Some(4) => false,
            Some(8) => true,
            _ => return Err(MISSING),
        };
        zones.insert(
            id.clone(),
            Zone {
                width,
                height,
                cells,
                diagonal,
            },
        );
    }
    if !terrain.is_empty() {
        return Err(INVALID);
    }
    let map = StaticMap {
        source_hash: source_hash.into(),
        entry: entry.into(),
        zones: Arc::new(zones),
        body: Arc::new(body),
    };
    // 任一可选角色的出生或效果绑定失败都拒绝整包，不在加载时删掉有问题的角色。
    for id in map.actor_ids() {
        map.start(id)?;
    }
    Ok(map)
}

pub(super) fn build(
    source_hash: String,
    entry: &str,
    docs: &BTreeMap<&str, &Value>,
) -> Result<StaticMap, &'static str> {
    let body = &docs.get(entry).ok_or(INVALID)?["body"];
    if body["cellMm"] != 1000 || body["tickHz"] != 60 {
        return Err(MISSING);
    }
    let mut zones = BTreeMap::new();
    for (id, row) in body["zones"].as_object().ok_or(INVALID)? {
        let (width, height, cells) = terrain::decode(row, docs)?;
        let diagonal = match row["neighbors"].as_u64() {
            Some(4) => false,
            Some(8) => true,
            _ => return Err(MISSING),
        };
        zones.insert(
            id.clone(),
            Zone {
                width,
                height,
                cells,
                diagonal,
            },
        );
    }
    if !zones.contains_key(identity(&body["entryZoneId"])?)
        || body["actors"].as_object().is_none_or(|m| m.is_empty())
    {
        return Err(INVALID);
    }
    Ok(StaticMap {
        entry: entry.into(),
        source_hash,
        zones: Arc::new(zones),
        body: Arc::new(body.clone()),
    })
}
