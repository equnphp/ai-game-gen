//! 手机对话按原请求核对本机回执；保留旧格式用于读取已保存历史。
use super::{Item, reply};
use crate::job_store::{Result, digest, need, now, uuid_text};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const PROTO: &str = "gg-project-dialogue-pair/1";
const TASK: &str = include_str!("task.txt");
// 本机授权和制作计划共享模型身份。历史回执继续按原请求号回读，不复用旧授权。
pub(crate) const MODEL: &str = "gamegen-ark/deepseek-v4-1-flash-261214";
pub(crate) const ENDPOINT: &str = "https://ark.cn-beijing.volces.com/api/v3/chat/completions";
pub(crate) fn model_label() -> String {
    format!("OpenCode · {} · 512 tokens", MODEL.split_once('/').unwrap().1)
}
const BAD: &str = "DIALOGUE_RECEIPT";
const EXPIRED: &str = "DIALOGUE_EXPIRED";
const OFF: &str = "DIALOGUE_UNAVAILABLE";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Offer {
    schema: String,
    pub offer_id: Uuid,
    challenge: Uuid,
    peer_id: Uuid,
    model: String,
    task_hash: String,
    reply_schema_hash: String,
    expires_at_unix_ms: i64,
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan {
    pub project: Uuid,
    pub conversation: Uuid,
    pub version: i64,
    pub offer: Offer,
    pub request: Uuid,
    pub call: Uuid,
    pub previous: Option<Uuid>,
    pub first: bool,
    pub answering: bool,
    pub included: bool,
    #[serde(default)]
    pub earlier: bool,
    pub wire: Value,
    pub basis: Value,
    pub plan: Value,
    pub grant: Uuid,
}
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Receipt {
    schema: String,
    offer_id: Uuid,
    challenge: Uuid,
    peer_id: Uuid,
    start_request_id: Uuid,
    model_call_id: Uuid,
    plan_hash: String,
    payload_hash: String,
    task_id: Uuid,
    pub status: String,
    provider_id: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    reply: Option<String>,
    result_hash: Option<String>,
}
/// 建档意图独立于模型授权。只有用户确认维度后才分配，且只派发一次。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Intent {
    pub origin: Uuid,
    pub request: Uuid,
    pub settings: Uuid,
    pub scene: Uuid,
    pub mode: String,
}
/// 冻结完整模板，重开时不能用新版默认值覆盖作者最初看到的候选。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Template {
    pub project: Uuid,
    pub intent: Intent,
    pub spec: crate::gameplay::blueprint::Spec,
    pub ui: crate::gameplay::hud::UiProgram,
    pub branch: Option<Uuid>,
}
impl Template {
    pub fn validate(&self, project: Uuid) -> bool {
        use crate::gameplay::View;
        let i = &self.intent;
        let ids = [project, i.origin, i.request, i.settings, i.scene];
        self.project == project
            && ids.iter().enumerate().all(|(n,k)| !k.is_nil() && !ids[..n].contains(k))
            && self.branch.is_none_or(|b| !b.is_nil())
            && matches!((i.mode.as_str(), self.spec.view),
                ("2d", View::Side | View::Top) | ("2.5d", View::Isometric) | ("3d", View::Spatial))
            && self.spec.validate().is_ok() && self.ui.check_edit(&self.spec).is_ok()
    }
}
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    // 按已核验的完整历史定位制作回合。讨论、追问和制作分开，不能用最近页的长度猜候选身份。
    pub latest_play: Option<Uuid>,
    // 与 latest_play 一起产生；页键绑定项目、会话、读取版本与偏移。
    pub latest_play_page: Option<super::history::Query>,
    // 仅保存已核验制作原号的分页位置，不复制历史正文。
    pub(crate) play_pages: std::collections::BTreeMap<Uuid, super::history::Query>,
    pub completed_turns: usize,
    pub template: Option<Box<Template>>,
    pub intent: Option<Intent>,
    pub answers: Vec<String>,
    pub pending: Option<Plan>,
    pub last: Option<Value>,
    pub last_id: Option<Uuid>,
    pub failed: Option<String>,
    pub invalid: bool,
    pub cancelled: bool,
    pub closed_unknown: bool,
    // 从本机原回执重建，摘要绝不反向替代历史正文。
    pub earlier: Option<Vec<String>>,
}
impl State {
    pub(crate) fn play_page(&self, request: Uuid) -> Option<super::history::Query> {
        self.play_pages.get(&request).copied()
    }
}
fn read_private<T: serde::de::DeserializeOwned>(path: &Path, cap: u64) -> Result<T> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| OFF)?;
    let meta = file.metadata().map_err(|_| OFF)?;
    need(
        meta.is_file() && meta.nlink() == 1 && meta.len() <= cap,
        BAD,
    )?;
    let mut buf = Vec::new();
    file.take(cap + 1).read_to_end(&mut buf).map_err(|_| OFF)?;
    need(buf.len() <= cap as usize, BAD)?;
    serde_json::from_slice(&buf).map_err(|_| BAD.to_owned())
}
pub(crate) fn hash(v: &Value) -> String {
    // 项目 serde_json 可能开启 preserve_order，统一按 UTF-8 键序重排。
    let mut v = v.clone();
    v.sort_all_objects();
    // 传输规范要求控制字符统一使用六字节转义；普通反斜杠对必须保持字面值。
    let mut out = String::new();
    let data = v.to_string();
    let mut chars = data.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let esc = chars.next().expect("JSON 转义");
        match esc {
            'n' => out.push_str(r"\u000a"),
            'r' => out.push_str(r"\u000d"),
            't' => out.push_str(r"\u0009"),
            'b' => out.push_str(r"\u0008"),
            'f' => out.push_str(r"\u000c"),
            _ => {
                out.push(ch);
                out.push(esc);
            }
        }
    }
    digest(out.as_bytes())
}
// 发起与复核共用范围定义，授权只对应本次外发和指定的方舟端点。
fn scope_hash(wire: &Value) -> String {
    hash(&json!({"purpose":"authoring","model":MODEL,"endpoint":ENDPOINT,"outbound":wire,
        "channel":"androidOpenCode","excludes":["assets","attachments","screenshots","structure"]}))
}
fn limit() -> Value {
    json!({"maxCalls":1,"maxInputTokens":32768,"maxOutputTokens":512,"timeoutMs":95000,"billingMode":"pay_per_use","maxExtraChargeMinor":null,"currency":"CNY"})
}
fn files(projects: &Path) -> Result<&Path> {
    projects.parent().ok_or_else(|| OFF.into())
}
const LOCAL: &str = "gg-project-dialogue-android/1";
fn process_id() -> Uuid {
    static ID: std::sync::OnceLock<Uuid> = std::sync::OnceLock::new();
    *ID.get_or_init(Uuid::new_v4)
}
pub(crate) fn offer(_projects: &Path) -> Result<Offer> {
    // 每次预览产生全新本机授权范围，不查看旧电脑邀请文件。
    Ok(Offer {
        schema: LOCAL.into(),
        offer_id: Uuid::new_v4(),
        challenge: Uuid::new_v4(),
        peer_id: process_id(),
        model: MODEL.into(),
        task_hash: digest(TASK.as_bytes()),
        reply_schema_hash: reply::SCHEMA_HASH.into(),
        expires_at_unix_ms: now() + 480000,
    })
}
impl Offer {
    fn check(&self, time: i64) -> Result<()> {
        need(
            self.schema == LOCAL
                && self.peer_id == process_id()
                && self.model == MODEL
                && self.reply_schema_hash == reply::SCHEMA_HASH
                && self.task_hash == digest(TASK.as_bytes())
                && [self.offer_id, self.peer_id, self.challenge]
                    .iter()
                    .all(|id| uuid_text(&id.to_string())),
            OFF,
        )?;
        need(
            self.expires_at_unix_ms > time + 95000 && self.expires_at_unix_ms <= time + 600000,
            EXPIRED,
        )
    }
}
pub(crate) fn safe(text: &str) -> Result<()> {
    let lower = text.to_ascii_lowercase();
    need(
        !text.trim().is_empty()
            && !text
                .chars()
                .any(|x| x.is_control() && !matches!(x, '\n' | '\r' | '\t'))
            && ![
                "://",
                "{file:",
                "{env:",
                "api_key",
                "api-key",
                "apikey",
                "authorization:",
                "access_token",
                "bearer ",
                "sk-",
                "ghp_",
                "密钥",
                "密码",
                "@",
                "/data/",
                "/home/",
                "/users/",
                "/storage/",
                "/sdcard/",
                "/mnt/",
                "localhost",
                "127.0.",
                "192.168.",
                "10.0.",
                "::1",
                "\\",
                ":/",
            ]
            .iter()
            .any(|s| lower.contains(s))
            && !text
                .split(|c: char| !c.is_ascii_digit() && c != '.')
                .any(|part| part.parse::<std::net::Ipv4Addr>().is_ok()),
        "DIALOGUE_PRIVATE",
    )
}
// 仅经本轮明确勾选引用已核实的首句和回答，不纳入当时模型的未采用建议。
pub fn earlier_inputs(item: &Item) -> Vec<String> {
    if let Some(stored) = &item.pair.earlier {
        return stored.clone();
    }
    let before = item
        .recent
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, r)| r.session == item.conversation)
        .nth(3)
        .map_or(0, |(n, _)| n);
    super::memory::compact(item.conversation, &item.recent[..before])
}
fn wire(item: &Item, input: &str, include: bool, earlier: bool) -> Result<Value> {
    safe(input)?;
    let mut items = Vec::new();
    // 旧服务会话只读展示。仅使用本项目、本配对协议已经核实的最近四轮。
    let history: Vec<_> = item
        .recent
        .iter()
        .rev()
        .filter(|r| r.session == item.conversation)
        .take(4)
        .collect();
    if earlier {
        need(include, "SCOPE_CHANGED")?;
        for text in earlier_inputs(item) {
            safe(&text)?;
            items.push(json!({"ref":format!("r{}",items.len()+1),"category":"text","kind":"user","text":text,"contentHash":digest(text.as_bytes())}));
        }
    }
    if include {
        for r in history.into_iter().rev() {
            for (kind, text) in [("user", &r.user), ("assistant", &r.answer)] {
                safe(text)?;
                items.push(json!({"ref":format!("r{}",items.len()+1),"category":"text","kind":kind,"text":text,"contentHash":digest(text.as_bytes())}));
            }
        }
    }
    let mut w = json!({"schema":"gg-project-dialogue-input/1","purpose":"authoring","taskVersion":"dialogue/1","input":input,"items":items,"replyKind":"dialogue","replySchemaHash":reply::SCHEMA_HASH});
    w.sort_all_objects();
    need(
        w.to_string().len() + TASK.len() + w.to_string().matches('\\').count() * 4 <= 28000,
        "DIALOGUE_SIZE",
    )?;
    Ok(w)
}
impl State {
    pub fn has_questions(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|v| v["kind"] == "clarification")
    }
    pub fn response(&self) -> Result<String> {
        let questions = self
            .last
            .as_ref()
            .and_then(|v| v["questions"].as_array())
            .ok_or(BAD)?;
        need(questions.len() == self.answers.len(), BAD)?;
        let mut lines = Vec::new();
        for (q, a) in questions.iter().zip(&self.answers) {
            if a.trim().is_empty() {
                need(q["required"] == false, BAD)?;
                continue;
            }
            need(
                q["allowFree"] == true
                    || q["choices"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|x| x["label"] == *a)),
                BAD,
            )?;
            lines.push(if questions.len() == 1 {
                a.clone()
            } else {
                format!("{} {}", q["prompt"].as_str().ok_or(BAD)?, a)
            });
        }
        need(!lines.is_empty(), BAD)?;
        Ok(lines.join("\n"))
    }
}
impl Plan {
    pub fn prepare(
        item: &Item,
        basis: Value,
        offer: Offer,
        first: bool,
        include: bool,
        earlier: bool,
    ) -> Result<Self> {
        let time = now();
        offer.check(time)?;
        need(
            item.pair.pending.is_none() && (!first || item.shell && item.recent.is_empty()),
            "DIALOGUE_BUSY",
        )?;
        let answering = !first && item.pair.has_questions();
        let response = if answering {
            item.pair.response()?
        } else {
            String::new()
        };
        let input = if first {
            &item.first
        } else if answering {
            &response
        } else {
            &item.draft
        };
        let wire = wire(item, input, include, earlier)?;
        let request = Uuid::new_v4();
        let call = Uuid::new_v4();
        let plan = json!({"schema":"gg-project-dialogue-plan/1","planId":Uuid::new_v4(),"projectId":item.project,"conversationId":item.conversation,
            "turnId":Uuid::new_v4(),"stageId":Uuid::new_v4(),"startRequestId":request,"modelCallId":call,
            "contextHash":hash(&json!([item.conversation,item.version,item.pair.last_id,&basis,&wire])),"baseHash":hash(&basis),
            "sourceHash":hash(&json!(&offer)),"scopeHash":scope_hash(&wire),"payloadHash":hash(&wire),"taskHash":offer.task_hash,
            "replySchemaHash":reply::SCHEMA_HASH,"limit":limit(),"expiresAtUnixMs":offer.expires_at_unix_ms});
        Ok(Self {
            project: item.project,
            conversation: item.conversation,
            version: item.version,
            offer,
            request,
            call,
            previous: item.pair.last_id,
            first,
            answering,
            included: include,
            earlier,
            wire,
            basis,
            plan,
            grant: Uuid::new_v4(),
        })
    }
    pub fn input(&self) -> &str {
        self.wire["input"].as_str().unwrap_or_default()
    }
    pub fn check(&self, item: &Item, basis: &Value, _projects: &Path) -> Result<()> {
        need(
            self.project == item.project
                && self.conversation == item.conversation
                && self.version == item.version
                && self.basis == *basis
                && self.previous == item.pair.last_id
                && item.pair.pending.is_none(),
            "SCOPE_CHANGED",
        )?;
        need(
            self.offer.check(now()).is_ok()
                && now() + 85000 < self.plan["expiresAtUnixMs"].as_i64().unwrap_or_default(),
            EXPIRED,
        )?;
        self.check_route()?;
        let response = if self.answering {
            item.pair.response()?
        } else {
            String::new()
        };
        let text = if self.first {
            &item.first
        } else if self.answering {
            &response
        } else {
            &item.draft
        };
        need(
            wire(item, text, self.included, self.earlier)? == self.wire,
            "SCOPE_CHANGED",
        )
    }
    // 仅在发起新外发时核对计费和模型。旧设备上的历史回执仍按原始摘要对账。
    fn check_route(&self) -> Result<()> {
        need(
            self.plan["limit"] == limit()
                && self.plan["sourceHash"] == hash(&json!(&self.offer))
                && self.plan["scopeHash"] == scope_hash(&self.wire)
                && self.plan["payloadHash"] == hash(&self.wire),
            "SCOPE_CHANGED",
        )
    }
    fn dir(&self, projects: &Path) -> Result<PathBuf> {
        Ok(files(projects)?.join(format!("dialogue-{}", self.offer.offer_id)))
    }
    fn publish_file(dir: &Path, name: &str, body: &Value) -> Result<()> {
        let tmp = dir.join(format!("{name}.pending"));
        let mut f = fs::OpenOptions::new()
            .mode(0o600)
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| OFF)?;
        f.write_all(body.to_string().as_bytes())
            .and_then(|_| f.sync_all())
            .and_then(|_| fs::rename(tmp, dir.join(format!("{name}.json"))))
            .map_err(|_| OFF.to_owned())
    }
    #[cfg(target_os = "android")]
    pub fn publish(&self, projects: &Path) -> Result<()> {
        // 消费本机刚提交的授权，不生成电脑可认领的 start.json。旧版仅能回读。
        self.offer.check(now())?;
        self.check_route()?;
        let dir = self.dir(projects)?;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|_| OFF)?;
        let base = json!({"offerId":self.offer.offer_id,"challenge":self.offer.challenge,"peerId":self.offer.peer_id,
            "startRequestId":self.request,"modelCallId":self.call,"taskId":Uuid::new_v4(),
            "planHash":hash(&self.plan),"payloadHash":hash(&self.wire)});
        let mut receipt = base.clone();
        receipt["schema"] = json!(PROTO);
        receipt["status"] = json!("accepted");
        Self::publish_file(&dir, "receipt", &receipt)?;
        let p = self.clone();
        let root = projects.to_owned();
        let dir2 = dir.clone();
        let mut error = receipt.clone();
        if std::thread::Builder::new()
            .name("gg-phone-turn".into())
            .spawn(move || {
                let mut progress = base;
                progress["schema"] = json!("gg-project-dialogue-progress/1");
                progress["phase"] = json!("streaming");
                let mut seq = 0u64;
                let prompt = format!("{} {}", TASK.trim(), p.wire);
                let result = crate::opencode_agent::android::mobile_cli::run(
                    p.request,
                    &prompt,
                    || p.stopping(&root),
                    |text| {
                        seq += 1;
                        progress["seq"] = json!(seq);
                        progress["text"] = json!(text);
                        let _ = Self::publish_file(&dir2, "progress", &progress);
                    },
                );
                let status = match result {
                    Ok(r) => {
                        for key in ["providerId", "inputTokens", "outputTokens"] {
                            receipt[key] = r[key].clone();
                        }
                        let raw = r["proposalJson"].as_str().unwrap_or_default().trim();
                        let raw = raw
                            .strip_prefix("```json")
                            .or_else(|| raw.strip_prefix("```"))
                            .and_then(|s| s.strip_suffix("```"))
                            .unwrap_or(raw)
                            .trim();
                        if let Ok(body) = reply::parse(raw, &[])
                            && safe(&body.to_string()).is_ok()
                        {
                            receipt["reply"] = json!(raw);
                            receipt["resultHash"] = json!(digest(raw.as_bytes()));
                            "succeeded"
                        } else {
                            "failed"
                        }
                    }
                    Err(e) if e == crate::opencode_agent::android::mobile_cli::STOPPED => {
                        "cancelled"
                    }
                    Err(e) if e == "OPENCODE_MODEL_UNAVAILABLE" => "failed",
                    Err(_) => "unknown",
                };
                receipt["status"] = json!(status);
                if Self::publish_file(&dir2, "receipt", &receipt).is_ok() {
                    let _ = fs::remove_file(dir2.join("progress.json"));
                }
            })
            .is_err()
        {
            error["status"] = json!("failed");
            Self::publish_file(&dir, "receipt", &error)?;
        }
        Ok(())
    }
    // 只允许读取原任务的正文投影。进度不写历史，不参与方案采用。
    pub fn progress(&self, projects: &Path, receipt: &Receipt) -> Result<Progress> {
        let dir = self.dir(projects)?;
        need(fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()), OFF)?;
        let value: Progress = read_private(&dir.join("progress.json"), 32768)?;
        value.check(self, receipt)?;
        Ok(value)
    }
    fn stop_value(&self, stop: Uuid) -> Value {
        json!({"schema":"gg-project-dialogue-stop/1","offerId":self.offer.offer_id,"challenge":self.offer.challenge,"peerId":self.offer.peer_id,
            "startRequestId":self.request,"modelCallId":self.call,"planHash":hash(&self.plan),"payloadHash":hash(&self.wire),"stopId":stop})
    }
    pub fn stopping(&self, projects: &Path) -> bool {
        let Ok(dir) = self.dir(projects) else {
            return false;
        };
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            return false;
        }
        let Ok(raw) = read_private::<Value>(&dir.join("stop.json"), 4096) else {
            return false;
        };
        raw["stopId"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .is_some_and(|id| uuid_text(&id.to_string()) && raw == self.stop_value(id))
    }
    pub fn stop(&self, projects: &Path) -> Result<()> {
        let dir = self.dir(projects)?;
        need(fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()), OFF)?;
        if self.stopping(projects) {
            return Ok(());
        }
        if dir.join("receipt.json").exists() {
            need(self.read(projects)?.status == "accepted", BAD)?;
        }
        // 临时文件必须独占。重复点击只检查原号，不能重新启动或改写回执。
        let tmp = dir.join("stop.pending");
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|_| OFF)?;
        file.write_all(self.stop_value(Uuid::new_v4()).to_string().as_bytes())
            .and_then(|_| file.sync_all())
            .and_then(|_| fs::rename(&tmp, dir.join("stop.json")))
            .map_err(|_| OFF.to_owned())
    }
    pub fn read(&self, projects: &Path) -> Result<Receipt> {
        let dir = self.dir(projects)?;
        need(fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()), OFF)?;
        let mut r: Receipt = read_private(&dir.join("receipt.json"), 262144)?;
        r.check(self)?;
        // 重启后已没有该代进程可供查询，不能重发，也不能把它当成成功。
        if self.offer.schema == LOCAL
            && self.offer.peer_id != process_id()
            && r.status == "accepted"
        {
            r.status = "unknown".into();
        }
        need(r.status != "cancelled" || self.stopping(projects), BAD)?;
        Ok(r)
    }
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Progress {
    schema: String,
    offer_id: Uuid,
    challenge: Uuid,
    peer_id: Uuid,
    pub start_request_id: Uuid,
    model_call_id: Uuid,
    plan_hash: String,
    payload_hash: String,
    task_id: Uuid,
    pub seq: u64,
    pub phase: String,
    pub text: String,
}
impl Progress {
    fn check(&self, p: &Plan, r: &Receipt) -> Result<()> {
        r.check(p)?;
        need(
            r.status == "accepted"
                && self.schema == "gg-project-dialogue-progress/1"
                && self.seq > 0
                && self.offer_id == r.offer_id
                && self.challenge == r.challenge
                && self.peer_id == r.peer_id
                && self.start_request_id == r.start_request_id
                && self.model_call_id == r.model_call_id
                && self.plan_hash == r.plan_hash
                && self.payload_hash == r.payload_hash
                && self.task_id == r.task_id
                && self.text.len() <= 12288,
            BAD,
        )?;
        match self.phase.as_str() {
            "running" | "stopping" => need(self.text.is_empty(), BAD),
            "streaming" => safe(&self.text),
            _ => Err(BAD.into()),
        }
    }
}
impl Receipt {
    // 已受理和无法核对的回执不在这个入口清理。未知结果只有用户明确选择结束才能归档。
    pub(super) fn check_finish(&self, p: &Plan, close_unknown: bool) -> Result<()> {
        self.check(p)?;
        need(
            if close_unknown {
                self.status == "unknown"
            } else {
                matches!(self.status.as_str(), "succeeded" | "failed" | "cancelled")
            },
            BAD,
        )
    }
    pub fn check(&self, p: &Plan) -> Result<()> {
        need(
            self.schema == PROTO
                && self.offer_id == p.offer.offer_id
                && self.peer_id == p.offer.peer_id
                && self.challenge == p.offer.challenge
                && self.start_request_id == p.request
                && self.model_call_id == p.call
                && self.payload_hash == hash(&p.wire)
                && self.plan_hash == hash(&p.plan)
                && uuid_text(&self.task_id.to_string())
                && matches!(
                    self.status.as_str(),
                    "accepted" | "succeeded" | "failed" | "unknown" | "cancelled"
                ),
            BAD,
        )?;
        if self.status == "succeeded" {
            let raw = self.reply.as_deref().ok_or(BAD)?;
            need(
                self.result_hash.as_ref() == Some(&digest(raw.as_bytes()))
                    && self.input_tokens.is_some_and(|n| (1..=32768).contains(&n))
                    && self.output_tokens.is_some_and(|n| (1..=512).contains(&n))
                    && self
                        .provider_id
                        .as_ref()
                        .is_some_and(|id| id.starts_with("msg_") && id.len() <= 256),
                BAD,
            )?;
            self.body()?;
        } else {
            need(self.reply.is_none() && self.result_hash.is_none(), BAD)?;
        }
        Ok(())
    }
    pub(super) fn archived(&self, request: Uuid, text: &str) -> Result<Value> {
        need(
            self.status == "succeeded" && self.start_request_id == request && self.schema == PROTO,
            BAD,
        )?;
        let body = self.body()?;
        need(
            self.result_hash()? == digest(self.reply.as_deref().ok_or(BAD)?.as_bytes())
                && visible(&body) == text,
            BAD,
        )?;
        Ok(body)
    }
    pub fn body(&self) -> Result<Value> {
        reply::parse(self.reply.as_deref().ok_or(BAD)?, &[])
    }
    pub fn result_hash(&self) -> Result<String> {
        self.result_hash.clone().ok_or_else(|| BAD.into())
    }
}
pub fn visible(body: &Value) -> String {
    let mut text = body["text"].as_str().unwrap_or_default().to_owned();
    for q in body["questions"].as_array().into_iter().flatten() {
        text.push_str(&format!("\n{}", q["prompt"].as_str().unwrap_or_default()));
        for c in q["choices"].as_array().into_iter().flatten() {
            text.push_str(&format!(" · {}", c["label"].as_str().unwrap_or_default()));
        }
    }
    for s in body["stages"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "\n{} · {}",
            s["title"].as_str().unwrap_or_default(),
            s["summary"].as_str().unwrap_or_default()
        ));
    }
    text
}

#[cfg(test)]
mod pair_tests {
    use super::*;
    use crate::project_dialogue::Record;
    #[test]
    fn ark_offer_matches_mobile_config() {
        let config: Value = serde_json::from_str(include_str!(
            "../../android/src/main/res/raw/gg_mobile_opencode.json"
        ))
        .unwrap();
        let (provider, model) = MODEL.split_once('/').unwrap();
        let plan = &config["provider"][provider];
        assert_eq!(config["model"], MODEL);
        assert_eq!(config["enabled_providers"], json!([provider]));
        assert_eq!(plan["whitelist"], json!([model]));
        assert_eq!(plan["models"][model]["id"], model);
        assert_eq!(
            plan["models"][model]["limit"]["output"],
            limit()["maxOutputTokens"]
        );
        assert_eq!(format!("{}/chat/completions", plan["options"]["baseURL"].as_str().unwrap()), ENDPOINT);
        assert_eq!(plan["env"], json!(["GAMEGEN_ARK_CALL_KEY"]));
        assert_eq!(plan["npm"], "@ai-sdk/openai-compatible");
        assert_eq!(plan["options"]["includeUsage"], true);
        assert!(plan["options"].get("apiKey").is_none());
        assert_eq!(plan["models"][model]["options"]["thinking"]["type"], "disabled");
        assert_eq!(limit()["billingMode"], "pay_per_use");
        assert!(limit()["maxExtraChargeMinor"].is_null());
        assert_eq!(model_label(), "OpenCode · deepseek-v4-1-flash-261214 · 512 tokens");
        let mut outdated = super::offer(Path::new("unused")).unwrap();
        outdated.model = "zhipuai-coding-plan/glm-5.4".into();
        assert!(outdated.check(now()).is_err());
    }
    fn item() -> Item {
        Item {
            project: Uuid::new_v4(),
            conversation: Uuid::new_v4(),
            name: "项目".into(),
            shell: true,
            version: 1,
            modified: 0,
            draft: "新问题".into(),
            first: "第一句".into(),
            queue: vec![],
            recent: vec![],
            pair: State::default(),
        }
    }
    fn offer() -> Offer {
        Offer {
            schema: LOCAL.into(),
            offer_id: Uuid::new_v4(),
            challenge: Uuid::new_v4(),
            peer_id: process_id(),
            model: MODEL.into(),
            task_hash: digest(TASK.as_bytes()),
            reply_schema_hash: reply::SCHEMA_HASH.into(),
            expires_at_unix_ms: now() + 480000,
        }
    }
    #[test]
    fn history_is_scoped_ordered_and_optional() {
        let mut i = item();
        for n in 0..7 {
            i.recent.push(Record {
                request: Uuid::new_v4(),
                session: if n == 5 {
                    Uuid::new_v4()
                } else {
                    i.conversation
                },
                hash: digest(b"a"),
                user: format!("问题{n}"),
                answer: format!("答复{n}"),
                delivery: None,
                context: vec![],
                decision: false,
            });
        }
        let fields = wire(&i, "接下来", true, false).unwrap();
        let a = fields["items"].as_array().unwrap();
        assert_eq!(a.len(), 8);
        i.recent[0].decision = true;
        let extended = wire(&i, "接下来", true, true).unwrap();
        assert_eq!(extended["items"][0]["text"], "问题0");
        assert_eq!(extended["items"].as_array().unwrap().len(), 9);
        assert!(wire(&i, "接下来", false, true).is_err());
        assert_eq!(a[0]["text"], "问题2");
        assert_eq!(a[7]["text"], "答复6");
        assert!(a.iter().all(|v| !v["text"].as_str().unwrap().contains('5')));
        assert_eq!(
            wire(&i, "接下来", false, false).unwrap()["items"],
            json!([])
        );
    }
    #[test]
    fn draft_progress_cannot_impersonate_a_different_call_or_delivery() {
        let i = item();
        let p = Plan::prepare(
            &i,
            json!({"projectId":i.project}),
            offer(),
            true,
            true,
            false,
        )
        .unwrap();
        let mut row = p.stop_value(Uuid::new_v4());
        row.as_object_mut().unwrap().remove("stopId");
        row["taskId"] = json!(Uuid::new_v4());
        row["schema"] = json!(PROTO);
        row["status"] = json!("accepted");
        let receipt: Receipt = serde_json::from_value(row.clone()).unwrap();
        row.as_object_mut().unwrap().remove("status");
        row["schema"] = json!("gg-project-dialogue-progress/1");
        row["phase"] = json!("streaming");
        row["seq"] = json!(1);
        row["text"] = json!("接下来");
        let mut valid: Progress = serde_json::from_value(row).unwrap();
        valid.check(&p, &receipt).unwrap();
        assert!(receipt.body().is_err());
        let mut terminal = receipt.clone();
        assert!(terminal.check_finish(&p, true).is_err());
        terminal.status = "unknown".into();
        assert!(terminal.check_finish(&p, false).is_err());
        terminal.check_finish(&p, true).unwrap();
        terminal.start_request_id = Uuid::new_v4();
        assert!(terminal.check_finish(&p, true).is_err());
        valid.text = "密钥".into();
        assert!(valid.check(&p, &receipt).is_err());
        valid.text = "下一轮".into();
        valid.task_id = Uuid::new_v4();
        assert!(valid.check(&p, &receipt).is_err());
    }
    #[test]
    fn gameplay_requires_bound_project_and_uses_only_its_confirmed_plan() {
        let mut i = item();
        i.first = "制作三维射击游戏".into();
        i.recent = vec![Record {
            request: Uuid::new_v4(),
            session: i.conversation,
            hash: digest(b"body"),
            user: "选巡逻".into(),
            answer: "巡逻方案".into(),
            delivery: Some(json!({"kind":"plan"})),
            context: vec![],
            decision: true,
        }];
        assert!(super::super::production::prompt(&i).is_none());
        i.shell = false;
        let mut foreign = i.recent[0].clone();
        foreign.session = Uuid::new_v4();
        foreign.answer = "其他项目".into();
        i.recent.push(foreign);
        let text = super::super::production::prompt(&i).unwrap();
        assert!(text.contains("选巡逻") && text.contains("巡逻方案") && !text.contains("其他项目"));
        i.pair.last = Some(json!({"kind":"clarification"}));
        assert!(super::super::production::prompt(&i).is_none());
    }
    #[test]
    fn gameplay_preview_never_drops_the_plan_tail_or_reverses_decisions() {
        let mut i = item();
        i.shell = false;
        i.first = "三维探险".into();
        let mut row = Record {
            request: Uuid::new_v4(),
            session: i.conversation,
            hash: digest(b"plan"),
            user: "低速".into(),
            answer: format!("{}最终检查点", "路线".repeat(800)),
            delivery: Some(json!({"kind":"plan"})),
            context: vec![],
            decision: true,
        };
        i.recent = vec![row.clone()];
        row.user = "高速".into();
        row.request = Uuid::new_v4();
        row.delivery = Some(json!({"kind":"discussion"}));
        i.recent.push(row.clone());
        let text = super::super::production::game_prompt(&i).unwrap();
        assert!(text.contains("最终检查点"));
        assert!(text.find("低速").unwrap() < text.find("高速").unwrap());
        assert_eq!(
            super::super::production::preflight(std::path::Path::new("."), Uuid::new_v4(), &text),
            Err("DIALOGUE_SIZE".into())
        );
        i.recent[0].answer = "原创训练场".into();
        row.user = "选择FPS".into();
        row.session = Uuid::new_v4();
        i.recent.push(row.clone());
        assert!(super::super::production::prompt(&i).is_none());
        row.session = i.conversation;
        i.recent.push(row.clone());
        assert!(super::super::production::prompt(&i).is_some());
        row.user = "不做FPS".into();
        i.recent.push(row);
        assert!(super::super::production::prompt(&i).is_none());
    }

    #[test]
    fn archive_requires_original_receipt_and_matching_message() {
        let i = item();
        let plan = Plan::prepare(
            &i,
            json!({"projectId":i.project}),
            offer(),
            true,
            true,
            false,
        )
        .unwrap();
        let raw = json!({"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"答复"})
            .to_string();
        let mut receipt:Receipt=serde_json::from_value(json!({
            "schema":PROTO,"offerId":plan.offer.offer_id,"peerId":plan.offer.peer_id,"challenge":plan.offer.challenge,
            "startRequestId":plan.request,"modelCallId":plan.call,"taskId":Uuid::new_v4(),"planHash":hash(&plan.plan),
            "payloadHash":hash(&plan.wire),"status":"succeeded","providerId":"msg_reply","inputTokens":217,
            "outputTokens":104,"reply":raw,"resultHash":digest(raw.as_bytes())
        })).unwrap();
        receipt.check(&plan).unwrap();
        receipt.archived(plan.request, "答复").unwrap();
        assert!(receipt.archived(Uuid::new_v4(), "答复").is_err());
        assert!(receipt.archived(plan.request, "另一句").is_err());
        receipt.output_tokens = Some(513);
        assert!(receipt.check(&plan).is_err());
        receipt.output_tokens = Some(512);
        receipt.result_hash = Some(digest(b"bad"));
        assert!(receipt.check(&plan).is_err());
    }
    #[test]
    fn questions_require_all_required_answers_and_respect_free_text() {
        let mut i = item();
        i.pair.last = Some(json!({"kind":"clarification","questions":[
            {"prompt":"哪个方向","required":true,"allowFree":false,"choices":[{"label":"左"}]},
            {"prompt":"还有呢","required":false,"allowFree":true}]}));
        for bad in ["右", ""] {
            i.pair.answers = vec![bad.into(), "补充".into()];
            assert!(i.pair.response().is_err());
        }
        i.pair.answers = vec!["左".into(), "补充".into()];
        assert_eq!(i.pair.response().unwrap(), "哪个方向 左\n还有呢 补充");
        assert!(wire(&i, "/data/private", true, false).is_err());
    }
    #[test]
    fn stale_quota_or_changed_payload_cannot_use_ark() {
        let i = item();
        let p = Plan::prepare(&i, json!({}), offer(), true, true, false).unwrap();
        p.check_route().unwrap();
        let mut stale = p.clone();
        stale.plan["limit"]["billingMode"] = json!("coding_plan");
        assert!(stale.check_route().is_err());
        let mut other = p.clone();
        other.wire["input"] = json!("替换输入");
        assert!(other.check_route().is_err());
        let mut wrong = p;
        wrong.offer.model = "zhipuai-coding-plan/glm-5.4".into();
        assert!(wrong.check_route().is_err());
    }
    #[test]
    fn offer_expiry_and_scope_change_prevent_publication() {
        let mut i = item();
        let mut expired = offer();
        expired.expires_at_unix_ms = now() + 2000;
        assert!(Plan::prepare(&i, json!({}), expired, true, true, false).is_err());
        let plan = Plan::prepare(&i, json!({}), offer(), true, true, false).unwrap();
        i.version += 1;
        assert_eq!(
            plan.check(&i, &json!({}), Path::new("unused")).unwrap_err(),
            "SCOPE_CHANGED"
        );
        assert_eq!(hash(&json!("一\n二")), digest("\"一\\u000a二\"".as_bytes()));
    }
}
