//! 内存中的配方运行地图；source_hash 由调用方绑定工程和完整配方，不冒充 Core 快照。
use super::{StaticMap, Zone};
use crate::motion_snapshot::adventure_id;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Arc};

const WIDTH: usize = 12;
const HEIGHT: usize = 8;
const INVALID: &str = "MOVE_INPUT_INVALID";

/// 四区使用一致的地形约定；越界位置也不能作为可行走格。
pub fn wall(_index: usize, x: usize, y: usize) -> bool {
    x >= WIDTH
        || y >= HEIGHT
        || x == 0
        || y == 0
        || x == WIDTH - 1
        || y == HEIGHT - 1
        || matches!((x, y), (5, 2) | (5, 3) | (7, 5))
}

/// 固定地形投影随玩法版本保存。再次打开时不从活动工程重抓地图，也不重放模型请求。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Atlas {
    pub name: String,
    pub source: String,
    pub width: usize,
    pub height: usize,
    cells: Vec<String>,
}
impl Atlas {
    pub fn count(&self) -> usize {
        self.cells.len()
    }
    pub fn check(&self, count: usize) -> Result<(), &'static str> {
        if !(2..=4).contains(&count)
            || self.count() != count
            || !(12..=128).contains(&self.width)
            || !(8..=128).contains(&self.height)
            || self.source.len() > 256
            || self.source.is_empty()
            || self.name.len() > 512
            || self.cells.iter().any(|s| {
                s.len() != self.width * self.height || !s.bytes().all(|v| v == b'.' || v == b'#')
            })
        {
            return Err(INVALID);
        }
        Ok(())
    }
    pub fn generate(
        name: String,
        source: String,
        count: usize,
        width: usize,
        height: usize,
        blocked: impl Fn(usize, usize, usize) -> bool,
    ) -> Result<Self, &'static str> {
        if !(2..=4).contains(&count) || !(12..=128).contains(&width) || !(8..=128).contains(&height)
        {
            return Err(INVALID);
        }
        let cells = (0..count)
            .map(|i| {
                (0..width * height)
                    .map(|j| {
                        if blocked(i, j % width, j / width) {
                            '#'
                        } else {
                            '.'
                        }
                    })
                    .collect()
            })
            .collect();
        let a = Self {
            name,
            source,
            width,
            height,
            cells,
        };
        a.check(count)?;
        Ok(a)
    }
    pub fn landscape(
        r: &crate::motion_snapshot::recipe::Recipe,
        width: usize,
    ) -> Result<Self, &'static str> {
        use sha2::{Digest, Sha256};
        let seed =
            Sha256::digest(serde_json::to_vec(&(&r.title, &r.regions)).map_err(|_| INVALID)?);
        let height = (width * 2 / 3).max(8);
        Self::generate(
            format!("{} × {}", width, height),
            format!("landscape/1/{seed:x}"),
            r.regions.len(),
            width,
            height,
            |i, x, y| {
                // 保留横向主路和两侧出入口，奇数行列相通，种子只改变区内支路与视线。
                x == 0
                    || y == 0
                    || x + 1 == width
                    || y + 1 == height
                    || (y != 4
                        && x % 2 == 0
                        && y % 2 == 0
                        && seed[(x * 17 + y * 5 + i * 7) % 32] < 112)
            },
        )
    }
    // 普通地图只取已验证的静态格网；有额外实体碰撞或动态门时不能把它们静默丢弃。
    pub fn from_core(m: &StaticMap) -> Result<Self, &'static str> {
        if m.body["shapes"]
            .as_object()
            .ok_or(INVALID)?
            .values()
            .any(|s| s["role"] != "sensor" || s["blocksSight"] == true)
        {
            return Err(INVALID);
        }
        let entry = m.body["entryZoneId"].as_str().ok_or(INVALID)?;
        let mut layers: Vec<_> = m.zones.iter().collect();
        layers.sort_by_key(|(id, _)| id.as_str() != entry);
        let first = layers.first().ok_or(INVALID)?.1;
        let (w, h) = (first.width, first.height);
        if layers
            .iter()
            .any(|(_, z)| z.width != w || z.height != h || z.cells.len() != w * h)
        {
            return Err(INVALID);
        }
        Self::generate(
            m.body["name"].as_str().unwrap_or("Core").to_owned(),
            m.source_hash().into(),
            layers.len(),
            w,
            h,
            |i, x, y| !layers[i].1.cells[y * w + x],
        )
    }
}
impl StaticMap {
    pub(crate) fn world_dimensions(&self) -> [usize; 2] {
        let z = &self.zones[&name(20)];
        [z.width, z.height]
    }
    pub(crate) fn world_wall(&self, index: usize, x: usize, y: usize) -> bool {
        let z = &self.zones[&name(20 + index as u8)];
        x >= z.width || y >= z.height || !z.cells[y * z.width + x]
    }
}

fn name(n: u8) -> String {
    adventure_id(n).to_string()
}

// 触发器只在区域邻接存在时创建，避免首尾区域产生不存在的出口。
fn add_exit(
    shapes: &mut Map<String, Value>,
    flows: &mut Map<String, Value>,
    zone: &str,
    actor: &str,
    sensor: u8,
    flow: u8,
    x: u32,
    arrival: u8,
) {
    let sensor = name(sensor);
    shapes.insert(
        sensor.clone(),
        json!({
            "name":"区域出口", "zoneId":zone, "xMm":x, "zMm":4500,
            "enabled":true, "visible":false, "blocksSight":false,
            "role":"sensor", "open":false, "responses":{(actor):"trigger"},
            "defaultResponse":"ignore", "kind":"circle", "radiusMm":200
        }),
    );
    flows.insert(
        name(flow),
        json!({
            "name":"区域传送", "sourceId":sensor, "actorId":actor,
            "event":"enter", "repeat":"perEntry",
            "action":{"type":"transfer", "arrivalId":name(arrival)}
        }),
    );
}

/// 在已绑定的配方身份下创建 2～4 个区域；此入口不读取或声明作者工程文档。
pub(super) fn build(source_hash: String, count: usize) -> Result<StaticMap, &'static str> {
    build_on(source_hash, count, None)
}
pub(crate) fn build_on(
    source_hash: String,
    count: usize,
    atlas: Option<&Atlas>,
) -> Result<StaticMap, &'static str> {
    let (width, height) = if let Some(a) = atlas {
        a.check(count)?;
        (a.width, a.height)
    } else {
        (WIDTH, HEIGHT)
    };
    let right = (width * 1000 - 1500) as u32;
    if !(2..=4).contains(&count) {
        return Err(INVALID);
    }
    let actor = name(10);
    let spawn = name(30);
    let mut zones = BTreeMap::new();
    let mut zone_rows = Map::new();
    let mut anchors = Map::new();
    let mut shapes = Map::new();
    let mut flows = Map::new();
    let entry_zone = name(20);
    anchors.insert(
        spawn.clone(),
        json!({
            "name":"出生", "zoneId":entry_zone, "xMm":2500, "zMm":4500,
            "yawMilliDeg":90000, "role":"spawn"
        }),
    );
    for index in 0..count {
        let i = index as u8;
        let zone = name(20 + i);
        let cells = if let Some(a) = atlas {
            a.cells[index].bytes().map(|c| c == b'.').collect()
        } else {
            (0..HEIGHT)
                .flat_map(|y| (0..WIDTH).map(move |x| !wall(index, x, y)))
                .collect()
        };
        zones.insert(
            zone.clone(),
            Zone {
                width,
                height,
                cells,
                diagonal: false,
            },
        );
        // 地图引用是本次内存投影的内部身份，不表示存在对应的 Core 文档。
        zone_rows.insert(zone.clone(), json!({
            "name":format!("区域 {}", index + 1),
            "map":{"kind":"document", "type":"map.definition", "id":name(40 + i), "scopeDocumentId":null},
            "layerId":name(44 + i), "planeId":name(48 + i), "neighbors":4
        }));
        anchors.insert(
            name(31 + i),
            json!({
                "name":"左侧入口", "zoneId":zone, "xMm":2500, "zMm":4500,
                "yawMilliDeg":90000, "role":"arrival"
            }),
        );
        anchors.insert(
            name(35 + i),
            json!({
                "name":"右侧入口", "zoneId":zone, "xMm":right-1000, "zMm":4500,
                "yawMilliDeg":-90000, "role":"arrival"
            }),
        );
        if index + 1 < count {
            add_exit(
                &mut shapes,
                &mut flows,
                &zone,
                &actor,
                52 + i,
                60 + i,
                right,
                31 + i + 1,
            );
        }
        if index > 0 {
            add_exit(
                &mut shapes,
                &mut flows,
                &zone,
                &actor,
                56 + i,
                64 + i,
                1500,
                35 + i - 1,
            );
        }
    }
    let body = json!({
        "name":"冒险区域", "entryZoneId":entry_zone, "cellMm":1000, "tickHz":60,
        "zones":zone_rows,
        "actors":{(actor.clone()):{
            "name":"角色", "spawnId":spawn, "radiusMm":220, "heightMm":1800,
            "speedMmPerSec":3500, "accelMmPerSec2":12000, "brakeMmPerSec2":12000
        }},
        "anchors":anchors, "shapes":shapes, "flows":flows
    });
    let map = StaticMap {
        source_hash,
        entry: name(11),
        zones: Arc::new(zones),
        body: Arc::new(body),
    };
    // 运行时统一复用真实碰撞和视线投影，所有区域的入口与敌人起点都必须有净空。
    let opened = map.initial_gates()?;
    for index in 0..count {
        let zone = name(20 + index as u8);
        for point in [
            [2500., 4500.],
            [f64::from(right - 1000), 4500.],
            [6500., 4500.],
        ] {
            map.at_foot(&actor, &zone, point, &opened)?;
        }
        if atlas.is_some() {
            let view = map.at_foot(&actor, &zone, [2500., 4500.], &opened)?;
            for x in [1500., 6500., f64::from(right)] {
                view.plan_from_spawn([x, 4500.], width * height)
                    .map_err(|_| INVALID)?;
            }
        }
        map.sight(&zone, &opened, None)?;
    }
    map.start(&actor)?;
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_count_and_shared_walkability_are_bounded() {
        assert!(build("test".into(), 1).is_err());
        assert!(build("test".into(), 5).is_err());
        let map = build("test".into(), 4).unwrap();
        assert_eq!(map.source_hash(), "test");
        assert_eq!(map.zones.len(), 4);
        assert_eq!(map.body["entryZoneId"], name(20));
        assert_eq!(map.body["actors"][name(10)]["radiusMm"], 220);
        for index in 0..4 {
            let zone = &map.zones[&name(20 + index as u8)];
            assert_eq!((zone.width, zone.height, zone.diagonal), (12, 8, false));
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    assert_eq!(zone.cells[y * WIDTH + x], !wall(index, x, y));
                }
            }
            assert!(!wall(index, 2, 4) && !wall(index, 6, 4) && !wall(index, 9, 4));
            assert!(wall(index, 5, 2) && wall(index, 5, 3) && wall(index, 7, 5));
            assert!(wall(index, WIDTH, 4));
        }
    }

    #[test]
    fn region_entries_and_exits_reference_neighboring_zones() {
        let map = build("test".into(), 3).unwrap();
        for index in 0..3_u8 {
            let zone = name(20 + index);
            let left = &map.body["anchors"][name(31 + index)];
            let right = &map.body["anchors"][name(35 + index)];
            assert_eq!(left["zoneId"], zone);
            assert_eq!(
                (left["xMm"].as_u64(), right["xMm"].as_u64()),
                (Some(2500), Some(9500))
            );
            if index < 2 {
                assert_eq!(
                    map.body["flows"][name(60 + index)]["action"]["arrivalId"],
                    name(32 + index)
                );
            }
            if index > 0 {
                assert_eq!(
                    map.body["flows"][name(64 + index)]["action"]["arrivalId"],
                    name(34 + index)
                );
            }
        }
        assert_eq!(map.body["flows"].as_object().unwrap().len(), 4);
    }
}
