//! 资源库读回不依赖对话记录。列表提供候选身份，活动版本由 Core 再次核对。
use super::{Error, Model};
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub id: Uuid,
    pub(super) version: Uuid,
    pub(super) hash: String,
    pub(super) size: usize,
}

impl Entry {
    pub fn parse(row: &Value) -> Option<Self> {
        let id = Uuid::parse_str(row["assetId"].as_str()?).ok()?;
        let version = Uuid::parse_str(row["versionId"].as_str()?).ok()?;
        let hash = row["contentHash"].as_str()?;
        let size = row["byteLength"].as_str()?.parse::<usize>().ok()?;
        let meta = &row["metadata"];
        let origin = &meta["provenance"];
        // 只允许当前配对任务产出的本地原件。外部 GLB 沿用普通导入与许可流程。
        if id.is_nil()
            || version.is_nil()
            || !(1..=4194304).contains(&size)
            || !hash.strip_prefix("sha256:").is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
            || row["mediaType"] != "model/gltf-binary"
            || row["hash"] != hash
            || row["localOnly"] != true
            || row["source"]["kind"] != "generated"
            || row["license"]["status"] != "unknown"
            || row["license"]["identifier"] != "unknown"
            || meta["assetType"] != "model"
            || meta["logicalPath"] != format!("/Generated/{id}")
            || origin["sourceKind"] != "generated"
            || origin["localOnly"] != true
            || origin["sourceHash"] != hash
            || origin["commercialUse"] != "unknown"
            || meta["model"]["originalHash"] != hash
        {
            return None;
        }
        Some(Self {
            id,
            version,
            hash: hash.to_owned(),
            size,
        })
    }

    pub(super) fn load(
        &self,
        head: &str,
        row: &Value,
        read: impl FnOnce(&str, usize) -> Result<Vec<u8>, String>,
    ) -> Result<Model, String> {
        if row["headRevision"] != head || Self::parse(row).as_ref() != Some(self) {
            return Err("MODEL_VERSION_CHANGED".into());
        }
        let bytes = read(&self.hash, self.size)?;
        self.decode(&bytes, row).map_err(str::to_owned)
    }

    fn decode(&self, bytes: &[u8], row: &Value) -> Result<Model, Error> {
        if bytes.len() != self.size {
            return Err("MODEL_CONTENT_MISMATCH");
        }
        let model = Model::from_verified_bytes(bytes, &self.hash)?;
        if model.metadata()? != row["metadata"]["model"] {
            return Err("MODEL_CONTENT_MISMATCH");
        }
        Ok(model)
    }

    #[cfg(target_os = "android")]
    pub(crate) fn read(
        &self,
        host: &mut crate::core_host::CoreHost,
        project: &str,
        head: &str,
    ) -> Result<Model, String> {
        let row = crate::request(
            host,
            "asset.read",
            Some(project),
            None,
            serde_json::json!({"assetId":self.id.to_string()}),
        )?;
        self.load(head, &row, |hash, n| host.model_blob(hash, n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn original() -> (Value, Vec<u8>) {
        let model = crate::asset3d::compile(&super::super::tests::model().to_string()).unwrap();
        let id = Uuid::new_v4();
        let hash = model.hash();
        (
            json!({"assetId":id.to_string(),"versionId":Uuid::new_v4().to_string(),"headRevision":"12",
            "contentHash":hash,"hash":hash,"byteLength":model.glb.len().to_string(),
            "mediaType":"model/gltf-binary","localOnly":true,"source":{"kind":"generated"},
            "license":{"status":"unknown","identifier":"unknown"},
            "metadata":{"model":model.metadata().unwrap(),"assetType":"model","logicalPath":format!("/Generated/{id}"),
            "provenance":{"sourceKind":"generated","sourceHash":hash,"localOnly":true,"commercialUse":"unknown"}}}),
            model.glb,
        )
    }
    #[test]
    fn read_without_chat() {
        let (row, raw) = original();
        let item = Entry::parse(&row).unwrap();
        let result = item
            .load("12", &row, |hash, size| {
                assert_eq!(hash, row["contentHash"]);
                assert_eq!(size, raw.len());
                Ok(raw.clone())
            })
            .unwrap();
        assert_eq!(result.glb, raw);
        assert_eq!(
            (result.tracks(), result.emitters(), result.lights()),
            (2, 1, 1)
        );
    }
    #[test]
    fn stale_or_other_source_stops_before_read() {
        let (row, _) = original();
        let item = Entry::parse(&row).unwrap();
        for (path, value) in [
            ("/versionId", json!(Uuid::new_v4().to_string())),
            ("/headRevision", json!("13")),
            ("/localOnly", json!(false)),
            ("/metadata/provenance/sourceKind", json!("local")),
            ("/metadata/model/originalHash", json!("bad")),
            ("/byteLength", json!("4194305")),
            ("/license/status", json!("restricted")),
        ] {
            let mut changed = row.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(
                item.load("12", &changed, |_, _| panic!("stale read"))
                    .is_err()
            );
        }
    }
    #[test]
    fn damaged_asset_never_previews() {
        let (mut row, mut raw) = original();
        let item = Entry::parse(&row).unwrap();
        row["metadata"]["model"]["triangles"] = json!(0);
        assert!(item.load("12", &row, |_, _| Ok(raw.clone())).is_err());
        *raw.last_mut().unwrap() ^= 1;
        assert!(item.load("12", &row, |_, _| Ok(raw)).is_err());
    }
}
