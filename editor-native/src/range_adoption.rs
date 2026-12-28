//! 新关仅写空白场景，调整战斗只替换规则文档。模型没有路径和操作选择权。
use crate::{
    author_transaction, core_host::CoreHost, project::Snapshot, range_objects, request,
    request_with_id,
};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub start: Uuid,
    pub base: String,
    pub branch: String,
    pub snapshot: String,
    pub data: Value,
}

#[derive(Clone, Debug)]
pub(crate) struct Review {
    pub candidate: Candidate,
    pub scene: String,
    pub proposal: String,
    pub validated: String,
    pub count: usize,
    preserved: Option<(Value, Value)>,
}

// 版本与正文必须同时匹配，不能把旧版回读当成新版采用成功。
fn rules_readback_matches(read: &Value, version: u32, expected: &Value) -> bool {
    read["kind"] == "scene3d.fps_rules"
        && read["schemaVersion"] == version
        && read["body"] == *expected
}

// 调整提案不能携带任何场景可写路径。武器数组按稳定的目标 ID 顺序展开到实际人数。
fn update_rules(old: &Value, patch: &Value) -> Result<Value, String> {
    if old["goal"] != "hit_all_targets" || old["combat"]["mode"] != "combat" {
        return Err("FPS_EMPTY_SCENE_REQUIRED".into());
    }
    let mut result = old.clone();
    let n = old["targetObjectIds"].as_array().ok_or("FPS_EMPTY")?.len();
    let guns = patch["enemyWeapons"]
        .as_array()
        .filter(|x| !x.is_empty() && x.len() <= n)
        .ok_or("FPS_EMPTY")?;
    let cfg = &mut result["combat"];
    if patch["outfit"] != "keep" {
        cfg["enemy"]["outfit"] = patch["outfit"].clone();
    }
    for field in [
        "squad",
        "shotAudio",
        "ak47",
        "playerGrenades",
        "enemyGrenades",
    ] {
        cfg[field] = patch[field].clone()
    }
    cfg["enemyWeapons"] = Value::Array(guns.iter().cycle().take(n).cloned().collect());
    Ok(result)
}
impl Candidate {
    pub(crate) fn tuning(&self) -> bool {
        self.data["format"] == "fps-tune/1"
    }
    fn document_id(&self) -> String {
        range_objects::object_id(&self.start, "rules", 0).to_string()
    }
    fn commit_id(&self) -> Uuid {
        range_objects::object_id(&self.start, "adopt", 0)
    }
    pub fn present(&self, view: &Snapshot) -> bool {
        let id = self.document_id();
        view.documents
            .iter()
            .any(|d| d["kind"] == "scene3d.fps_rules" && d["id"] == id)
    }
    pub fn current(&self, view: &Snapshot) -> bool {
        view.head == self.base
            && view.branch_id.as_ref() == Some(&self.branch)
            && !view.read_only
            && view
                .range_context
                .as_ref()
                .is_some_and(|(s, _)| s == &self.snapshot)
            && view.documents.iter().any(|d| d["kind"] == "scene3d")
            && if self.tuning() {
                view.documents
                    .iter()
                    .filter(|d| d["kind"] == "scene3d.fps_rules")
                    .count()
                    == 1
                    && view.documents.iter().any(|d| {
                        d["kind"] == "scene3d.fps_rules"
                            && matches!(d["schemaVersion"].as_u64(), Some(2 | 4))
                    })
            } else {
                !view
                    .documents
                    .iter()
                    .any(|d| d["kind"] == "scene3d.fps_rules")
            }
    }
    pub fn inspect(&self, host: &mut CoreHost, view: &Snapshot) -> Result<Review, String> {
        if !self.current(view) {
            return Err("REVISION_CONFLICT".into());
        }
        let project = view.project_id.as_deref().ok_or("PROJECT_REQUIRED")?;
        let info = request(host, "project.read", Some(project), None, json!({}))?;
        if info["headRevision"] != self.base {
            return Err("REVISION_CONFLICT".into());
        }
        let scene = info["rootDocuments"]["defaultSceneId"]
            .as_str()
            .ok_or("SCENE_REQUIRED")?;
        let doc = request(
            host,
            "document.read",
            Some(project),
            Some(&self.base),
            json!({"documentId":scene}),
        )?;
        if doc["kind"] != "scene3d" || doc["schemaVersion"] != 1 {
            return Err("FPS_EMPTY_SCENE_REQUIRED".into());
        }
        let mut ops = vec![];
        let (body, rules, version, preserved) = if self.tuning() {
            let rule = view
                .documents
                .iter()
                .find(|d| d["kind"] == "scene3d.fps_rules")
                .ok_or("FPS_EMPTY")?;
            let old = request(
                host,
                "document.read",
                Some(project),
                Some(&self.base),
                json!({"documentId":rule["id"]}),
            )?;
            if old["contentHash"] != rule["contentHash"]
                || old["body"]["sceneDocumentId"] != scene
                || old["schemaVersion"] != rule["schemaVersion"]
            {
                return Err("REVISION_CONFLICT".into());
            }
            let rules = update_rules(&old["body"], &self.data)?;
            // 删除旧规则与创建新代以同一笔事务提交，失败不会留下没有规则的中间版本。
            ops.push(json!({"kind":"delete_document","documentId":rule["id"]}));
            (
                doc["body"].clone(),
                rules.clone(),
                4,
                Some((doc["contentHash"].clone(), rules)),
            )
        } else {
            if doc["body"]["objects"] != json!([]) || doc["body"]["resources"] != json!([]) {
                return Err("FPS_EMPTY_SCENE_REQUIRED".into());
            }
            let (body, rules) = range_objects::convert(&self.data, scene, self.start)?;
            for key in ["name", "gravity", "moveSpeed", "objects"] {
                if doc["body"][key] != body[key] {
                    ops.push(json!({"kind":"set_field","documentId":scene,"path":format!("/{key}"),"value":body[key]}));
                }
            }
            (body, rules, range_objects::rules_version(&self.data)?, None)
        };
        ops.push(json!({"kind":"create_document","documentId":self.document_id(),"documentKind":"scene3d.fps_rules",
            "schemaVersion":version,"body":rules}));
        let proposal = request(
            host,
            "document.propose",
            Some(project),
            Some(&self.base),
            json!({"operations":ops}),
        )?;
        if proposal["baseRevision"] != self.base || proposal["normalizedOperations"] != json!(ops) {
            return Err("FPS_PROPOSAL_MISMATCH".into());
        }
        let verified = request(
            host,
            "document.validate",
            Some(project),
            Some(&self.base),
            json!({"proposalId":proposal["proposalId"],"proposalHash":proposal["proposalHash"]}),
        )?;
        if verified["baseRevision"] != self.base
            || verified["registryHash"] != info["schemaCatalogHash"]
            || verified["diagnostics"] != json!([])
            || verified["requiredAssets"] != json!([])
        {
            return Err("FPS_VALIDATION_MISMATCH".into());
        }
        Ok(Review {
            preserved,
            candidate: self.clone(),
            scene: scene.into(),
            count: body["objects"].as_array().ok_or("FPS_EMPTY")?.len(),
            proposal: proposal["proposalId"]
                .as_str()
                .ok_or("PROPOSAL_EXPIRED")?
                .into(),
            validated: verified["validatedHash"]
                .as_str()
                .ok_or("PROPOSAL_EXPIRED")?
                .into(),
        })
    }
}

impl Review {
    pub fn adopt(&self, host: &mut CoreHost, view: &Snapshot) -> Result<(), String> {
        let project = view.project_id.as_deref().ok_or("PROJECT_REQUIRED")?;
        let c = &self.candidate;
        if !c.current(view) {
            return Err("REVISION_CONFLICT".into());
        }
        // 提交断线只核原号，绝不另起事务重复生成。
        let id = c.commit_id();
        let revision = if let Some(revision) = author_transaction::lookup(host, project, id)? {
            revision
        } else {
            match request_with_id(
                host,
                id,
                "document.commit",
                Some(project),
                Some(&c.base),
                json!({"proposalId":self.proposal,"validatedHash":self.validated}),
            )
            .and_then(|r| author_transaction::receipt(&r))
            {
                Ok(r) => r,
                Err(e) => author_transaction::lookup(host, project, id)?.ok_or(e)?,
            }
        };
        let scene = request(
            host,
            "document.read",
            Some(project),
            Some(&revision),
            json!({"documentId":self.scene}),
        )?;
        let rules = request(
            host,
            "document.read",
            Some(project),
            Some(&revision),
            json!({"documentId":c.document_id()}),
        )?;
        if let Some((digest, expected)) = &self.preserved {
            if scene["kind"] != "scene3d"
                || scene["contentHash"] != *digest
                || !rules_readback_matches(&rules, 4, expected)
            {
                return Err("FPS_READBACK".into());
            }
            return Ok(());
        }
        let (expected, expected_rules) = range_objects::convert(&c.data, &self.scene, c.start)?;
        let rules_version = range_objects::rules_version(&c.data)?;
        // Core 可规范化对象顺序和浮点表示，按身份核对成员。
        let objects = scene["body"]["objects"].as_array().ok_or("FPS_READBACK")?;
        if scene["kind"] != "scene3d"
            || scene["body"]["name"] != expected["name"]
            || objects.len() != self.count
            || !expected["objects"].as_array().is_some_and(|items| {
                items.iter().all(|o| {
                    objects
                        .iter()
                        .any(|x| x["id"] == o["id"] && x["kind"] == o["kind"])
                })
            })
            || !rules_readback_matches(&rules, rules_version, &expected_rules)
        {
            return Err("FPS_READBACK".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 第三版只要任务参数或战斗配置被省略或替换，原号提交也不算回读成功。
    #[test]
    fn defuse_readback_keeps_both_rule_sections() {
        let body = json!({"goal":"defuse", "combat":{"mode":"combat"},
            "objective":{"fuseSeconds":30,"plan":"split","roundsToWin":2}});
        let read = json!({"kind":"scene3d.fps_rules","schemaVersion":3,"body":body});
        assert!(rules_readback_matches(&read, 3, &body));
        assert!(!rules_readback_matches(&read, 2, &body));
        for key in ["combat", "objective"] {
            let mut bad = read.clone();
            bad["body"].as_object_mut().unwrap().remove(key);
            assert!(!rules_readback_matches(&bad, 3, &body));
        }
        let mut bad = read;
        bad["body"]["objective"]["roundsToWin"] = json!(1);
        assert!(!rules_readback_matches(&bad, 3, &body));
    }

    #[test]
    fn rules_readback_requires_exact_version_kind_and_body() {
        let body = json!({"goal":"hit_all_targets", "combat":{"mode":"combat"}});
        let mut value = json!({"kind":"scene3d.fps_rules", "schemaVersion":2, "body":body});
        assert!(rules_readback_matches(&value, 2, &body));
        assert!(!rules_readback_matches(&value, 1, &body));
        value["body"]["combat"]["mode"] = json!("range");
        assert!(!rules_readback_matches(&value, 2, &body));
        value["body"] = body.clone();
        value["kind"] = json!("scene3d");
        assert!(!rules_readback_matches(&value, 2, &body));
        value["kind"] = json!("scene3d.fps_rules");
        value.as_object_mut().unwrap().remove("schemaVersion");
        assert!(!rules_readback_matches(&value, 2, &body));
        value["schemaVersion"] = json!(1);
        assert!(rules_readback_matches(&value, 1, &body));
    }
}

#[test]
fn tuning_preserves_ids_and_objective() {
    let original = json!({"goal":"hit_all_targets","yawCdeg":613,"targetObjectIds":["B","A","C"],
        "sceneDocumentId":"scene","combat":{"mode":"combat","weapon":"mp5","enemy":{"outfit":"urban"}}});
    let patch = json!({"format":"fps-tune/1","enemyWeapons":["mp5","ak47","rail"],"outfit":"human_urban",
        "squad":true,"shotAudio":true,"ak47":true,"playerGrenades":true,"enemyGrenades":true});
    let result = update_rules(&original, &patch).unwrap();
    for key in ["goal", "targetObjectIds", "sceneDocumentId", "yawCdeg"] {
        assert_eq!(result[key], original[key]);
    }
    assert_eq!(result["combat"]["enemyWeapons"], patch["enemyWeapons"]);
    assert_eq!(result["combat"]["weapon"], "mp5");
    assert!(update_rules(&json!({"goal":"defuse"}), &patch).is_err());
}
