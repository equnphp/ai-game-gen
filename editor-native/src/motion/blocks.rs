//! 将已校验的固定地形展开为原生玩家块。作者工程、试运行和存档都不能进入投影。
use super::super::digest;
use super::{INVALID, StaticMap, identity};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, &'static str>;

fn encode(mut value: Value) -> Result<Vec<u8>> {
    // 合同仅允许整数。不得因序列化小数或把 1.0 当成 1 而产生跨构建差异。
    fn valid(v: &Value) -> bool {
        match v {
            Value::Number(n) => n.is_i64() || n.is_u64(),
            Value::Array(rows) => rows.iter().all(valid),
            Value::Object(fields) => fields.values().all(valid),
            _ => true,
        }
    }
    if !valid(&value) {
        return Err(INVALID);
    }
    value.sort_all_objects();
    serde_json::to_vec(&value).map_err(|_| INVALID)
}

impl StaticMap {
    pub(crate) fn player_blocks(&self) -> Result<BTreeMap<String, Vec<u8>>> {
        let mut blocks = BTreeMap::new();
        blocks.insert("blocks/space.json".into(), encode((*self.body).clone())?);
        for (id, zone) in self.zones.iter() {
            let row = &self.body["zones"][id];
            // 逻辑路径只能由标准 UUID 形成，不能使用作者输入的名称或路径。
            if identity(&json!(id))? != id || zone.cells.len() != zone.width * zone.height {
                return Err(INVALID);
            }
            let cells: Vec<u8> = zone.cells.iter().copied().map(u8::from).collect();
            let data = json!({"zoneId":id,"planeId":identity(&row["planeId"])?,
                "layerId":identity(&row["layerId"])?,"width":zone.width,"height":zone.height,
                "walkable":cells});
            blocks.insert(format!("blocks/zones/{id}.json"), encode(data)?);
        }
        Ok(blocks)
    }

    /// 投影随实际通行块和规则变化，不能用快照号、作者文件摘要或运行代替代。
    pub(crate) fn player_hash(&self, rules: &str, capabilities: &[String]) -> Result<String> {
        if capabilities.windows(2).any(|pair| pair[0] >= pair[1])
            || capabilities
                .iter()
                .any(|v| v.is_empty() || !v.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err(INVALID);
        }
        let blocks:Vec<_>=self.player_blocks()?.into_iter().map(|(name,bytes)|{
            json!({"logicalName":name,"bytes":bytes.len(),"sha256":format!("sha256:{:x}",Sha256::digest(bytes))})
        }).collect();
        digest(
            &json!({"entryDocumentId":self.entry,"rulesHash":rules,"capabilities":capabilities,"blocks":blocks}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_snapshot::gate_tests::{body, load, sample};

    #[test]
    #[ignore = "需要当次 Core 样本"]
    fn player_blocks_do_not_carry_author_or_live_state() {
        let samples = sample("GG_MOTION_SAMPLES=");
        let rules = format!("sha256:{:x}", Sha256::digest(include_bytes!("blocks.rs")));
        let mut versions = Vec::new();
        for sample in samples.as_array().unwrap() {
            let map = load(sample).unwrap();
            let blocks = map.player_blocks().unwrap();
            let doc = body(sample);
            assert_eq!(blocks.len(), 1 + doc["zones"].as_object().unwrap().len());
            assert_eq!(
                serde_json::from_slice::<Value>(&blocks["blocks/space.json"]).unwrap(),
                *doc
            );
            let mut rows = Vec::new();
            for (name, raw) in &blocks {
                rows.push(json!({"logicalName":name,"bytes":raw.len(),"sha256":format!("sha256:{:x}",Sha256::digest(raw))}));
                if name == "blocks/space.json" {
                    continue;
                }
                let zone: Value = serde_json::from_slice(raw).unwrap();
                let id = zone["zoneId"].as_str().unwrap();
                assert_eq!(name, &format!("blocks/zones/{id}.json"));
                assert_eq!(zone.as_object().unwrap().len(), 6);
                assert_eq!(zone["layerId"], doc["zones"][id]["layerId"]);
                assert_eq!(zone["planeId"], doc["zones"][id]["planeId"]);
                let cells = zone["walkable"].as_array().unwrap();
                assert_eq!(
                    cells.len() as u64,
                    zone["width"].as_u64().unwrap() * zone["height"].as_u64().unwrap()
                );
                assert!(cells.iter().all(|n| n == 0 || n == 1));
                for (index, cell) in cells.iter().enumerate() {
                    assert_eq!(cell, &json!(u8::from(map.zones[id].cells[index])));
                }
            }
            let actual = map.player_hash(&rules, &[]).unwrap();
            assert_eq!(actual,digest(&json!({"entryDocumentId":map.entry,"rulesHash":rules,"capabilities":[],"blocks":rows})).unwrap());
            assert!(map.player_hash(&rules, &["b".into(), "a".into()]).is_err());
            assert!(map.player_hash(&rules, &["a".into(), "a".into()]).is_err());
            versions.push(actual);
        }
        assert_eq!(versions.len(), 2);
        assert_ne!(versions[0], versions[1]);
    }
}
