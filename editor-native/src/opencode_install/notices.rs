//! Windows x64 OpenCode 分发通知的离线读取与材料核验；不授信自报审核或发行结论。

use crate::core_host::{open_selected_file, wire};
use jsonschema::Retrieve;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path};

const SCHEMA: &[u8] = include_bytes!(
    "../../../native/contracts/opencode/opencode-distribution-notices.1/distribution-notices.schema.json"
);
const SCHEMA_HASH: &str = "fc70ae1a7411da0cc42e6c3c5ee1c79176bc0dcfdf12ac7bb0590d627b860d4a";
const MAX_NOTICE: usize = 8 * 1024 * 1024;
const SCHEMA_ID: &str = "gg-opencode-distribution-notices/1";

#[derive(Debug)]
pub struct NoticeSummary {
    pub schema: String,
    pub distribution: String,
    pub build_origin: String,
    pub archive_sha256: String,
    pub entry_sha256: String,
    pub component_count: usize,
    pub file_count: usize,
    pub review_count: usize,
    // 当前没有外部审核凭据验证器；收据自报的 true 不提升为本地已验证。
    pub dependency_notices_verified: bool,
    pub exact_binary_dependency_closure_verified: bool,
    pub release_permitted: bool,
}

struct DenyRetriever;
impl Retrieve for DenyRetriever {
    fn retrieve(
        &self,
        _uri: &jsonschema::Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err("external schema retrieval disabled".into())
    }
}

/// 只读通知。缺文件返回 None；存在但无效时拒绝，保留用户安装和诊断。
pub(super) fn read(
    root: &Path,
    installation: &super::InstalledComponent,
) -> Result<Option<NoticeSummary>, String> {
    let version = installation
        .version_hash
        .strip_prefix("sha256:")
        .unwrap_or(&installation.version_hash);
    if version.len() != 64
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("NOTICE_BINDING_MISMATCH".into());
    }
    let directory = root.join("notices/opencode").join(version);
    let path = directory.join("distribution-notices.json");
    if !super::path_exists(&path)? {
        return Ok(None);
    }
    let mut file = open_selected_file(&path).map_err(|_| "NOTICE_MATERIAL_INVALID".to_string())?;
    if !super::safe_file(&file) {
        return Err("NOTICE_MATERIAL_INVALID".into());
    }
    let mut raw = Vec::new();
    (&mut file)
        .take(MAX_NOTICE as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "NOTICE_MATERIAL_INVALID".to_string())?;
    if raw.is_empty() || raw.len() > MAX_NOTICE || raw.starts_with(&[0xef, 0xbb, 0xbf]) || raw.contains(&0) {
        return Err("NOTICE_SCHEMA_INVALID".into());
    }
    let text = std::str::from_utf8(&raw).map_err(|_| "NOTICE_SCHEMA_INVALID".to_string())?;
    if text.chars().any(|ch| ch == '\u{feff}') {
        return Err("NOTICE_SCHEMA_INVALID".into());
    }
    let value = wire::parse(&raw, MAX_NOTICE).map_err(|fault| fault.0)?;
    validate_schema(&value)?;
    validate_binding(&value, installation)?;
    validate_graph(&value)?;
    validate_materials(&value, &directory)?;
    validate_review_subjects(&value)?;
    let files = value["files"].as_array().ok_or("NOTICE_SCHEMA_INVALID")?;
    let components = value["components"].as_array().ok_or("NOTICE_SCHEMA_INVALID")?;
    let reviews = value["reviews"].as_array().ok_or("NOTICE_SCHEMA_INVALID")?;
    Ok(Some(NoticeSummary {
        schema: SCHEMA_ID.into(),
        distribution: text_value(&value, "distribution")?.into(),
        build_origin: text_value(&value["build"], "origin")?.into(),
        archive_sha256: text_value(&value, "archiveSha256")?.into(),
        entry_sha256: text_value(&value, "entrySha256")?.into(),
        component_count: components.len(),
        file_count: files.len(),
        review_count: reviews.len(),
        dependency_notices_verified: false,
        exact_binary_dependency_closure_verified: false,
        release_permitted: false,
    }))
}

fn validate_schema(value: &Value) -> Result<(), String> {
    if format!("{:x}", Sha256::digest(SCHEMA)) != SCHEMA_HASH {
        return Err("NOTICE_SCHEMA_INVALID".into());
    }
    let schema: Value = serde_json::from_slice(SCHEMA).map_err(|_| "NOTICE_SCHEMA_INVALID".to_string())?;
    let validator = jsonschema::draft202012::options()
        .with_retriever(DenyRetriever)
        .build(&schema)
        .map_err(|_| "NOTICE_SCHEMA_INVALID".to_string())?;
    if !validator.is_valid(value) {
        return Err("NOTICE_SCHEMA_INVALID".into());
    }
    Ok(())
}

fn validate_binding(value: &Value, installation: &super::InstalledComponent) -> Result<(), String> {
    let item = &value["installation"];
    if text_value(item, "componentId")? != installation.component_id
        || text_value(item, "version")? != installation.version
        || text_value(item, "versionHash")? != installation.version_hash
        || text_value(item, "entry")? != installation.entry
        || number_value(item, "archiveBytes")? != installation.archive_bytes
        || number_value(item, "entryBytes")? != installation.entry_bytes
        || text_value(value, "platform")? != "windows-x86_64"
        || text_value(value, "archiveSha256")? != installation.source_hash
        || text_value(value, "entrySha256")? != installation.entry_sha256
        || text_value(value, "sourceRevision")? != installation.release_revision
    {
        return Err("NOTICE_BINDING_MISMATCH".into());
    }
    Ok(())
}

fn validate_graph(value: &Value) -> Result<(), String> {
    let components = value["components"].as_array().ok_or("NOTICE_SCHEMA_INVALID")?;
    let files = value["files"].as_array().ok_or("NOTICE_SCHEMA_INVALID")?;
    let mut by_id = BTreeMap::new();
    for component in components {
        let id = text_value(component, "componentId")?;
        if by_id.insert(id, component).is_some() {
            return Err("NOTICE_SCHEMA_INVALID".into());
        }
    }
    if by_id.keys().copied().ne(sorted_keys(by_id.keys().copied())) {
        return Err("NOTICE_SCHEMA_INVALID".into());
    }
    let mut file_kinds = BTreeMap::new();
    for file in files {
        let id = text_value(file, "fileId")?;
        if file_kinds.insert(id, text_value(file, "kind")?).is_some() {
            return Err("NOTICE_SCHEMA_INVALID".into());
        }
    }
    if file_kinds.keys().copied().ne(sorted_keys(file_kinds.keys().copied())) {
        return Err("NOTICE_SCHEMA_INVALID".into());
    }
    let root = text_value(value, "rootComponentId")?;
    let root_component = *by_id.get(root).ok_or("NOTICE_CLOSURE_UNPROVEN")?;
    if text_value(root_component, "distributedAs")? != "entry" {
        return Err("NOTICE_CLOSURE_UNPROVEN".into());
    }
    let mut used_files = BTreeSet::new();
    let mut reachable = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        if !reachable.insert(id) {
            continue;
        }
        let component = by_id.get(id).ok_or("NOTICE_CLOSURE_UNPROVEN")?;
        for field in ["licenseFileIds", "noticeFileIds", "deliveryFileIds"] {
            for reference in array(component, field)? {
                let file_id = reference.as_str().ok_or("NOTICE_SCHEMA_INVALID")?;
                require_file(&file_kinds, file_id, field, &mut used_files)?;
            }
        }
        let evidence = text_value(component, "binaryEvidenceFileId")?;
        require_kind(&file_kinds, evidence, &["build_evidence", "sbom"], "binaryEvidenceFileId")?;
        used_files.insert(evidence);
        if text_value(component, "review")? == "verified" {
            let review = component["reviewEvidenceFileId"].as_str().ok_or("NOTICE_SCHEMA_INVALID")?;
            require_kind(&file_kinds, review, &["review_evidence"], "reviewEvidenceFileId")?;
            used_files.insert(review);
        }
        for dependency in array(component, "dependsOn")? {
            let dependency = dependency.as_str().ok_or("NOTICE_SCHEMA_INVALID")?;
            if dependency == id || !by_id.contains_key(dependency) {
                return Err("NOTICE_CLOSURE_UNPROVEN".into());
            }
            pending.push(dependency);
        }
        for field in ["licenseFileIds", "noticeFileIds", "deliveryFileIds", "dependsOn"] {
            let values = array(component, field)?;
            let ids = values.iter().map(|v| v.as_str().unwrap_or("")).collect::<Vec<_>>();
            if ids.iter().collect::<BTreeSet<_>>().len() != ids.len() || ids != sorted_keys(ids.iter().copied()) {
                return Err("NOTICE_SCHEMA_INVALID".into());
            }
        }
    }
    if reachable.len() != by_id.len() {
        return Err("NOTICE_CLOSURE_UNPROVEN".into());
    }
    let build = &value["build"];
    let evidence = text_value(build, "buildEvidenceFileId")?;
    require_kind(&file_kinds, evidence, &["build_evidence"], "buildEvidenceFileId")?;
    used_files.insert(evidence);
    if !build["sbomFileId"].is_null() {
        let sbom = build["sbomFileId"].as_str().ok_or("NOTICE_SCHEMA_INVALID")?;
        require_kind(&file_kinds, sbom, &["sbom"], "sbomFileId")?;
        used_files.insert(sbom);
    }
    for review in array(value, "reviews")? {
        let evidence = text_value(review, "evidenceFileId")?;
        require_kind(&file_kinds, evidence, &["review_evidence"], "evidenceFileId")?;
        used_files.insert(evidence);
    }
    for id in file_kinds.keys() {
        if !used_files.contains(*id) {
            return Err("NOTICE_MATERIAL_INVALID".into());
        }
    }
    Ok(())
}

fn validate_materials(value: &Value, directory: &Path) -> Result<(), String> {
    let mut paths = BTreeSet::new();
    for file in array(value, "files")? {
        let path = text_value(file, "path")?;
        if !path.starts_with("materials/") || path.contains('\\') || path.contains("//") {
            return Err("NOTICE_MATERIAL_INVALID".into());
        }
        let relative = Path::new(path);
        if relative.components().any(|part| !matches!(part, Component::Normal(_))) {
            return Err("NOTICE_MATERIAL_INVALID".into());
        }
        for part in relative.components() {
            let Component::Normal(part) = part else { return Err("NOTICE_MATERIAL_INVALID".into()) };
            let text = part.to_str().ok_or("NOTICE_MATERIAL_INVALID".to_string())?;
            if text.len() > 120
                || text.ends_with('.')
                || text.ends_with(' ')
                || !text.bytes().all(|b| b.is_ascii_alphanumeric() || b"+_-.".contains(&b))
                || matches!(text.to_ascii_lowercase().as_str(), "con" | "prn" | "aux" | "nul")
            {
                return Err("NOTICE_MATERIAL_INVALID".into());
            }
        }
        if !paths.insert(path.to_ascii_lowercase()) {
            return Err("NOTICE_MATERIAL_INVALID".into());
        }
        let full = directory.join(relative);
        let mut material = open_selected_file(&full).map_err(|_| "NOTICE_MATERIAL_INVALID".to_string())?;
        if !super::safe_file(&material) {
            return Err("NOTICE_MATERIAL_INVALID".into());
        }
        let expected = number_value(file, "bytes")?;
        if material.metadata().map_err(|_| "NOTICE_MATERIAL_INVALID".to_string())?.len() != expected {
            return Err("NOTICE_MATERIAL_INVALID".into());
        }
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut total = 0u64;
        loop {
            let count = material.read(&mut buffer).map_err(|_| "NOTICE_MATERIAL_INVALID".to_string())?;
            if count == 0 { break }
            total += count as u64;
            if total > expected { return Err("NOTICE_MATERIAL_INVALID".into()) }
            digest.update(&buffer[..count]);
        }
        if total != expected || format!("sha256:{:x}", digest.finalize()) != text_value(file, "sha256")? {
            return Err("NOTICE_MATERIAL_INVALID".into());
        }
    }
    Ok(())
}

fn validate_review_subjects(value: &Value) -> Result<(), String> {
    let mut subject = value.clone();
    if let Some(object) = subject.as_object_mut() {
        object.remove("reviews");
        object.remove("dependencyNoticesVerified");
        object.remove("exactBinaryDependencyClosureVerified");
        object.remove("releasePermitted");
    }
    let top_reviews = array(value, "reviews")?
        .iter()
        .filter_map(|review| review["evidenceFileId"].as_str())
        .collect::<BTreeSet<_>>();
    let component_reviews = array(value, "components")?
        .iter()
        .filter_map(|component| component["reviewEvidenceFileId"].as_str())
        .collect::<BTreeSet<_>>();
    if let Some(files) = subject["files"].as_array_mut() {
        files.retain(|file| {
            let id = file["fileId"].as_str().unwrap_or("");
            !(top_reviews.contains(id) && !component_reviews.contains(id))
        });
    }
    let raw = serde_json::to_vec(&subject).map_err(|_| "NOTICE_REVIEW_REQUIRED".to_string())?;
    let digest = format!("sha256:{:x}", Sha256::digest(raw));
    for review in array(value, "reviews")? {
        if text_value(review, "subjectSha256")? != digest {
            return Err("NOTICE_REVIEW_REQUIRED".into());
        }
    }
    Ok(())
}

fn require_file<'a>(files: &BTreeMap<&'a str, &'a str>, id: &'a str, field: &str, used: &mut BTreeSet<&'a str>) -> Result<(), String> {
    let allowed: &[&str] = match field {
        "licenseFileIds" => &["license"],
        "noticeFileIds" => &["notice", "copyright"],
        "deliveryFileIds" => &["source", "object", "relink", "instructions", "other"],
        _ => return Err("NOTICE_SCHEMA_INVALID".into()),
    };
    require_kind(files, id, allowed, field)?;
    used.insert(id);
    Ok(())
}

fn require_kind(files: &BTreeMap<&str, &str>, id: &str, allowed: &[&str], field: &str) -> Result<(), String> {
    if !allowed.contains(&files.get(id).ok_or("NOTICE_MATERIAL_INVALID")?) {
        return Err(format!("{field}:NOTICE_MATERIAL_INVALID"));
    }
    Ok(())
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value[key].as_array().ok_or_else(|| "NOTICE_SCHEMA_INVALID".to_string())
}
fn text_value<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key].as_str().ok_or_else(|| "NOTICE_SCHEMA_INVALID".to_string())
}
fn number_value(value: &Value, key: &str) -> Result<u64, String> {
    value[key].as_u64().ok_or_else(|| "NOTICE_SCHEMA_INVALID".to_string())
}
fn sorted_keys<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut keys = keys.collect::<Vec<_>>();
    keys.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn installation() -> super::super::InstalledComponent {
        super::super::InstalledComponent {
            version_hash: "sha256:1111111111111111111111111111111111111111111111111111111111111111".into(),
            component_id: "opencode".into(),
            version: "1.3.14".into(),
            platform: "windows-x86_64".into(),
            source: "https://github.com/anomalyco/opencode/releases/download/v1.3.14/opencode-windows-x64.zip".into(),
            source_hash: "sha256:67c540063777870dcb778b04618f2940c7be35eb4f9b581f490643ba5553c72b".into(),
            archive_bytes: 54_548_579,
            release_revision: "cc50b778eb1dfb909b667af0d08d26ba88e8e529".into(),
            entry: "bin/opencode.exe".into(),
            entry_sha256: "sha256:19b184cea2ee6fd93aba1d88af5d6ec1d1ff66bc39d92f24c89ff0d1f281eb50".into(),
            entry_bytes: 179_754_048,
            embedded_runtime_version: "Bun 1.3.11".into(),
            dependency_notices_verified: false,
        }
    }

    fn document() -> Value {
        json!({
            "schema": SCHEMA_ID,
            "platform": "windows-x86_64",
            "installation": {
                "componentId": "opencode",
                "version": "1.3.14",
                "versionHash": "sha256:1111111111111111111111111111111111111111111111111111111111111111",
                "entry": "bin/opencode.exe",
                "archiveBytes": 54_548_579,
                "entryBytes": 179_754_048
            },
            "archiveSha256": "sha256:67c540063777870dcb778b04618f2940c7be35eb4f9b581f490643ba5553c72b",
            "entrySha256": "sha256:19b184cea2ee6fd93aba1d88af5d6ec1d1ff66bc39d92f24c89ff0d1f281eb50",
            "sourceRevision": "cc50b778eb1dfb909b667af0d08d26ba88e8e529",
            "distribution": "bundled",
            "build": {
                "origin": "upstream_release",
                "buildId": "test-build",
                "source": "test-source",
                "sourceSha256": "sha256:2222222222222222222222222222222222222222222222222222222222222222",
                "sourceLockSha256": "sha256:3333333333333333333333333333333333333333333333333333333333333333",
                "buildEvidenceFileId": "build-evidence",
                "sbomFileId": null
            },
            "rootComponentId": "opencode-main",
            "components": [{
                "componentId": "opencode-main",
                "name": "OpenCode",
                "version": "1.3.14",
                "kind": "application",
                "source": "test-source",
                "sourceSha256": "sha256:2222222222222222222222222222222222222222222222222222222222222222",
                "distributedAs": "entry",
                "binaryEvidenceFileId": "build-evidence",
                "copyright": ["Test copyright"],
                "spdxExpression": "MIT",
                "licenseFileIds": ["license-main"],
                "noticeFileIds": [],
                "noticeRequirement": "not_required",
                "deliveryRequirement": "not_required",
                "deliveryFileIds": [],
                "review": "pending",
                "reviewEvidenceFileId": null,
                "dependsOn": []
            }],
            "files": [{
                "fileId": "build-evidence",
                "kind": "build_evidence",
                "path": "materials/build.json",
                "bytes": 2,
                "sha256": "sha256:4444444444444444444444444444444444444444444444444444444444444444",
                "source": "test"
            }, {
                "fileId": "license-main",
                "kind": "license",
                "path": "materials/LICENSE",
                "bytes": 2,
                "sha256": "sha256:5555555555555555555555555555555555555555555555555555555555555555",
                "source": "test"
            }],
            "dependencyNoticesVerified": false,
            "exactBinaryDependencyClosureVerified": false,
            "reviews": [],
            "releasePermitted": false
        })
    }

    #[test]
    fn valid_minimal_notice_passes_schema_binding_and_graph() {
        let value = document();
        validate_schema(&value).unwrap();
        validate_binding(&value, &installation()).unwrap();
        validate_graph(&value).unwrap();
        validate_review_subjects(&value).unwrap();
    }

    #[test]
    fn binding_tamper_and_dependency_cycle_are_rejected() {
        let mut value = document();
        value["installation"]["version"] = json!("other");
        assert_eq!(validate_binding(&value, &installation()).unwrap_err(), "NOTICE_BINDING_MISMATCH");
        let mut value = document();
        value["components"][0]["dependsOn"] = json!(["opencode-main"]);
        assert_eq!(validate_graph(&value).unwrap_err(), "NOTICE_CLOSURE_UNPROVEN");
    }
}
