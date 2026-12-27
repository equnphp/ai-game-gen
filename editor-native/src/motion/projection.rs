//! 入口区的静态通行版本。只用于固定原件的碰撞和规划诊断，不推断事件已经发生。
use super::{INVALID, MISSING, identity, terrain};
use crate::motion::{Blocker, Controller, Error, Kinematics, Point, Route, Shape, Space};
use serde_json::Value;
use std::collections::BTreeMap;

struct Zone {
    width: usize,
    height: usize,
    cells: Vec<bool>,
    diagonal: bool,
}

pub struct StaticMap {
    source_hash: String,
    zones: BTreeMap<String, Zone>,
    body: Value,
}

pub struct ActorSpace {
    space: Space,
    ids: Vec<String>,
    spawn: Point,
    radius: u32,
    params: Kinematics,
    diagonal: bool,
}

impl ActorSpace {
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
fn center(v: &Value) -> Result<[i32; 2], &'static str> {
    Ok([int(&v["xMm"])?, int(&v["zMm"])?])
}

fn shape(item: &Value) -> Result<Shape, &'static str> {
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
        let actor = self.body["actors"].get(actor_id).ok_or(INVALID)?;
        let entry = identity(&self.body["entryZoneId"])?;
        let zone = self.zones.get(entry).ok_or(INVALID)?;
        let spawn = &self.body["anchors"][identity(&actor["spawnId"])?];
        if spawn["zoneId"] != entry || spawn["role"] != "spawn" {
            return Err(INVALID);
        }
        let spawn = center(spawn)?.map(f64::from);
        let radius = int(&actor["radiusMm"])?;
        if !(50..=2000).contains(&radius) {
            return Err(INVALID);
        }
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
                (Some("gate"), Some("block")) if item["open"] == true => continue,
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
        source_hash,
        zones,
        body: body.clone(),
    })
}
