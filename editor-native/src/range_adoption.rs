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
    pub(crate) version: u32,
    #[cfg(gg_android_fps)]
    pub(crate) trial: (Value,Value),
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
// 只从当前快照重建允许的规则字段，禁止借工作流替换地图、目标身份或角色资源。
pub(crate) fn flow_patch(old:&Value, patch:&Value, version:u64) -> Result<Value,String> {
    let fail="FPS_FLOW_INVALID";
    if patch["format"]!="local-fps-flow/1" || patch.as_object().map(|v|v.len())!=Some(2)
        || !(1..=5).contains(&version) {return Err(fail.into())}
    let data=&patch["rules"];
    let mut draft=old.clone();
    let yaw=data["yawCdeg"].as_i64().filter(|x|(-18000..18000).contains(x)).ok_or(fail)?;
    draft["yawCdeg"]=json!(yaw);
    if version>=2 {
        let c=&data["combat"];
        if !matches!(c["weapon"].as_str(),Some("rail"|"mp5"|"pulse"))
            && !(version>=4 && c["weapon"]=="ak47" && c["ak47"]==true){return Err(fail.into())}
        if !matches!(c["recoil"].as_str(),Some("standard"|"light"|"strong")){return Err(fail.into())}
        draft["combat"]["weapon"]=c["weapon"].clone();
        draft["combat"]["recoil"]=c["recoil"].clone();
    }
    if version==3 {
        let obj=&data["objective"];
        if !matches!(obj["plan"].as_str(),Some("rush"|"split"|"flank"))
           || !matches!(obj["roundsToWin"].as_u64(),Some(1..=5))
           || !matches!(obj["fuseSeconds"].as_u64(),Some(20..=60)){return Err(fail.into())}
        for k in ["plan","roundsToWin","fuseSeconds"] { draft["objective"][k]=obj[k].clone() }
    }
    if version>=4 {
        let c=&data["combat"];
        for k in ["squad","shotAudio","ak47","playerGrenades","enemyGrenades"] {
            if !c[k].is_boolean(){return Err(fail.into())}
            draft["combat"][k]=c[k].clone();
        }
        let guns=c["enemyWeapons"].as_array().ok_or(fail)?;
        if Some(guns.len())!=old["targetObjectIds"].as_array().map(Vec::len)
            || !guns.iter().all(|v|matches!(v.as_str(),Some("rail"|"mp5"|"pulse"|"ak47"))){return Err(fail.into())}
        draft["combat"]["enemyWeapons"]=c["enemyWeapons"].clone();
    }
    if draft!=*data || draft==*old {return Err(fail.into())}
    Ok(draft)
}

impl Candidate {
    pub(crate) fn tuning(&self) -> bool {
        matches!(
            self.data["format"].as_str(),
            Some("fps-tune/1" | "fps-actor/1" | "local-fps-flow/1")
        )
    }
    fn document_id(&self) -> String {
        range_objects::object_id(&self.start, "rules", 0).to_string()
    }
    fn commit_id(&self) -> Uuid {
        range_objects::object_id(&self.start, "adopt", 0)
    }
    pub fn unchanged_actor(&self, view: &Snapshot) -> bool {
        self.data["format"] == "fps-actor/1"
            && view.head == self.base
            && view.branch_id.as_ref() == Some(&self.branch)
            && view
                .range_context
                .as_ref()
                .is_some_and(|(s, _)| s == &self.snapshot)
            && view
                .actor_settings
                .as_ref()
                .is_some_and(|cfg| actor_matches(cfg, &self.data))
    }
    pub fn present(&self, view: &Snapshot) -> bool {
        if self.unchanged_actor(view) {
            return true;
        }
        let id = self.document_id();
        view.documents
            .iter()
            .any(|d| d["kind"] == "scene3d.fps_rules" && d["id"] == id)
    }
    pub fn current(&self, view: &Snapshot) -> bool {
        if self.unchanged_actor(view) {
            return false;
        }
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
                            && (matches!(d["schemaVersion"].as_u64(), Some(2 | 4 | 5))
                            || (self.data["format"]=="local-fps-flow/1" && matches!(d["schemaVersion"].as_u64(),Some(1|3))))
                    })
            } else {
                !view
                    .documents
                    .iter()
                    .any(|d| d["kind"] == "scene3d.fps_rules")
            }
    }
    pub fn inspect(
        &self,
        host: &mut CoreHost,
        view: &Snapshot,
        root: &std::path::Path,
    ) -> Result<Review, String> {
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
        // 借一次独立只读会话，模型、动作和校验清单必须来自同一目录代次。
        #[cfg(gg_android_fps)]
        let catalog = crate::actor_sources::Catalog::from_rows(
            crate::asset_library::browse(host, root, &view.directory, project, &self.branch)?,
            &self.base,
        )?;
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
            let local = self.data["format"]=="local-fps-flow/1";
            let rules = if local {
                flow_patch(&old["body"], &self.data, rule["schemaVersion"].as_u64().ok_or("FPS_EMPTY")?)?
            } else if self.data["format"] == "fps-actor/1" {
                #[cfg(gg_android_fps)]
                {
                    let rules = update_actor(&old["body"], &self.data, |name, ext| {
                        catalog.bind(name, ext)
                    })?;
                    // 必须在提交前完成解码、自动蒙皮和战斗部件预检。失败不生成可采用候选。
                    crate::viewport::fps::validate_actor(host, project, &rules)?;
                    rules
                }
                #[cfg(not(gg_android_fps))]
                return Err("FPS_PROFILE_UNSUPPORTED".into());
            } else {
                update_rules(&old["body"], &self.data)?
            };
            let version = if local {
                rule["schemaVersion"].as_u64().ok_or("FPS_EMPTY")? as u32
            } else if rules["combat"].get("actor").is_some() {
                5
            } else {
                4
            };
            // 删除旧规则与创建新代以同一笔事务提交，失败不会留下没有规则的中间版本。
            ops.push(json!({"kind":"delete_document","documentId":rule["id"]}));
            (
                doc["body"].clone(),
                rules.clone(),
                version,
                Some((doc["contentHash"].clone(), rules)),
            )
        } else {
            if doc["body"]["objects"] != json!([]) || doc["body"]["resources"] != json!([]) {
                return Err("FPS_EMPTY_SCENE_REQUIRED".into());
            }
            // 不能信任控件层，一切可编辑布局在 Core 提案前再过一次封闭字段与可达性检查。
            #[cfg(gg_android_fps)]
            if crate::opencode_session::android_fps::validate(&self.data.to_string())? != self.data {
                return Err("FPS_PROPOSAL_MISMATCH".into())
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
        // Core 1.1 返回候选工程的全部资产，本提案不得新增或移除其中任一成员。
        #[cfg(gg_android_fps)]
        let required = json!(catalog.ids());
        #[cfg(not(gg_android_fps))]
        let required = json!([]);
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
            || verified["requiredAssets"] != required
        {
            return Err("FPS_VALIDATION_MISMATCH".into());
        }
        Ok(Review {
            version,
            #[cfg(gg_android_fps)]
            trial:(body.clone(), rules),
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
                || !rules_readback_matches(
                    &rules,
                    self.version,
                    expected,
                )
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

// 只调整角色的提案不携带枪械开关。二代没有显式开关，升级时补原运行默认值。
#[cfg(gg_android_fps)]
fn update_actor(
    old: &Value,
    patch: &Value,
    mut bind: impl FnMut(&str, &str) -> Result<Value, String>,
) -> Result<Value, String> {
    if old["goal"] != "hit_all_targets" || old["combat"]["mode"] != "combat" {
        return Err("FPS_EMPTY_SCENE_REQUIRED".into());
    }
    let n = old["targetObjectIds"].as_array().ok_or("FPS_EMPTY")?.len();
    let mut result = old.clone();
    let c = &mut result["combat"];
    if c.get("enemyWeapons").is_none() {
        c["enemyWeapons"] = json!(vec!["pulse"; n]);
        for k in [
            "squad",
            "shotAudio",
            "ak47",
            "playerGrenades",
            "enemyGrenades",
        ] {
            c[k] = false.into()
        }
    }
    let outfit = if patch["outfit"] == "keep" {
        match c["enemy"]["outfit"].as_str() {
            Some("woodland" | "human_woodland") => "human_woodland",
            Some("desert" | "human_desert") => "human_desert",
            _ => "human_urban",
        }
    } else {
        patch["outfit"].as_str().ok_or("FPS_ACTOR_INVALID")?
    };
    c["enemy"]["outfit"] = outfit.to_owned().into();
    if c.get("actor").is_none() {
        c["actor"] = json!({"build":"balanced","motion":"patrol","model":null,"walk":null});
    }
    for k in ["build", "motion"] {
        if patch[k] != "keep" {
            c["actor"][k] = patch[k].clone()
        }
    }
    for (k, ext) in [("model", "obj"), ("walk", "bvh")] {
        c["actor"][k] = match patch[k].as_str().ok_or("FPS_ACTOR_INVALID")? {
            "keep" => continue,
            "none" => Value::Null,
            name => bind(name, ext)?,
        }
    }
    if result == *old {
        return Err("FPS_ACTOR_UNCHANGED".into());
    }
    Ok(result)
}
#[cfg(all(gg_android_fps, test))]
#[test]
fn actor_change_is_local_and_keeps_pinned_sources() {
    let old = json!({"goal":"hit_all_targets","targetObjectIds":["a","b"],"combat":{"mode":"combat","enemy":{"outfit":"desert"},"weapon":"rail","shotAudio":true,"enemyWeapons":["mp5","ak47"]}});
    let proposal =
        json!({"outfit":"keep","build":"lean","motion":"guard","model":"兵.obj","walk":"keep"});
    let mut v = update_actor(&old, &proposal, |n, e| {
        assert_eq!((n, e), ("兵.obj", "obj"));
        Ok(json!({"assetId":"committed"}))
    })
    .unwrap();
    assert_eq!(v["combat"]["enemy"]["outfit"], "human_desert");
    for k in ["weapon", "shotAudio", "enemyWeapons"] {
        assert_eq!(v["combat"][k], old["combat"][k])
    }
    assert!(update_actor(&old, &proposal, |_, _| Err("NOT_FOUND".into())).is_err());
    let mut next = proposal.clone();
    next["model"] = "keep".into();
    next["motion"] = "assault".into();
    v = update_actor(&v, &next, |_, _| panic!()).unwrap();
    assert_eq!(v["combat"]["actor"]["model"]["assetId"], "committed");
    assert!(update_actor(&v, &next, |_, _| panic!()).is_err());
    next["model"] = "none".into();
    assert!(
        update_actor(&v, &next, |_, _| panic!()).unwrap()["combat"]["actor"]["model"].is_null()
    );
}

// 仅凭文件名不能推出内容相同。指定原件仍须走目录解析、版本与摘要核验。
fn actor_matches(cfg: &Value, patch: &Value) -> bool {
    let actor = &cfg["actor"];
    actor.is_object()
        && (patch["outfit"] == "keep" || patch["outfit"] == cfg["outfit"])
        && ["build", "motion"]
            .iter()
            .all(|k| patch[*k] == "keep" || patch[*k] == actor[*k])
        && ["model", "walk"]
            .iter()
            .all(|k| patch[*k] == "keep" || (patch[*k] == "none" && actor[*k].is_null()))
}
#[test]
fn repeated_actor_settings_skip_only_identical_selections() {
    let mut p = json!({"outfit":"human_urban","build":"heavy","motion":"guard","model":"keep","walk":"none"});
    let c = json!({"outfit":"human_urban","actor":{"build":"heavy","motion":"guard","model":{"assetId":"pinned"},"walk":null}});
    assert!(actor_matches(&c, &p));
    for (key, v) in [
        ("outfit", "human_desert"),
        ("build", "lean"),
        ("motion", "assault"),
        ("model", "none"),
        ("model", "pinned.obj"),
        ("walk", "other.bvh"),
    ] {
        let old = p[key].clone();
        p[key] = v.into();
        assert!(!actor_matches(&c, &p));
        p[key] = old;
    }
}
