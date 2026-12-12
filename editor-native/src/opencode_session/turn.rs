//! 模型轮次的持久意图。只保存身份与摘要，不保存提示正文或供应商凭据。
use super::{KnownSession, Result, SessionJournal, SessionState, check_upstream_id, durable, wire};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurnIntent {
    pub request_id: String,
    pub local_session_id: String,
    pub message_id: String,
    pub model_profile_id: String,
    pub model_profile_hash: String,
    pub prompt_hash: String,
    pub context_hash: String,
    pub plan_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnState {
    Prepared(TurnIntent),
    Accepted(TurnIntent),
    Unknown(TurnIntent),
    Completed(TurnIntent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredTurn {
    pub run_epoch: String,
    pub state: TurnState,
}

const COLUMNS: &str =
    "SELECT request_id,local_session_id,run_epoch,phase,record,upstream_message_id
    FROM turn_record WHERE store_id=?";

impl TurnIntent {
    pub fn validate(&self) -> Result<()> {
        if !wire::uuid(&self.request_id)
            || !wire::uuid(&self.local_session_id)
            || !wire::uuid(&self.model_profile_id)
        {
            return Err("OPENCODE_TURN_SCOPE_INVALID".into());
        }
        check_upstream_id(&self.message_id, "msg")?;
        if ![
            &self.model_profile_hash,
            &self.prompt_hash,
            &self.context_hash,
            &self.plan_hash,
        ]
        .into_iter()
        .all(|hash| {
            hash.strip_prefix("sha256:").is_some_and(|hex| {
                hex.len() == 64
                    && hex
                        .bytes()
                        .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
            })
        }) {
            return Err("OPENCODE_TURN_HASH_INVALID".into());
        }
        Ok(())
    }
}

impl SessionJournal {
    /// 先落轮次意图再允许宿主发 POST。相同请求只允许返回原 Prepared 记录。
    pub fn prepare_turn(&mut self, session: &KnownSession, intent: &TurnIntent) -> Result<bool> {
        intent.validate()?;
        let Some(stored_session) = self.session_status(&intent.local_session_id)? else {
            return Err("OPENCODE_SESSION_NOT_BOUND".into());
        };
        if !matches!(&stored_session.state, SessionState::Known { session: bound, .. } if bound == session)
            || session.scope.local_session_id != intent.local_session_id
        {
            return Err("OPENCODE_TURN_SCOPE_MISMATCH".into());
        }
        if let Some(stored) = self.turn_status(&intent.request_id)? {
            return match stored.state {
                TurnState::Prepared(previous) if previous == *intent => Ok(false),
                _ => Err("OPENCODE_TURN_REQUEST_CONFLICT".into()),
            };
        }
        if self.active_turn(&intent.local_session_id)?.is_some() {
            return Err("OPENCODE_TURN_BUSY".into());
        }
        self.db.transaction(|db| {
            let epoch = self.current_epoch(db)?;
            let record = durable::encode(intent)?;
            let result = db.run(
                "INSERT INTO turn_record(request_id,local_session_id,store_id,run_epoch,phase,record,upstream_message_id)
                 VALUES(?,?,?,?,0,?,?)",
                &[json!(intent.request_id), json!(intent.local_session_id),
                    json!(self.binding.service_store_id), json!(epoch), json!(record), json!(intent.message_id)],
            );
            result.map_err(|_| "OPENCODE_TURN_TRANSITION_CONFLICT".into())
        })?;
        Ok(true)
    }

    pub fn turn_status(&self, request_id: &str) -> Result<Option<StoredTurn>> {
        if !wire::uuid(request_id) {
            return Err("OPENCODE_REQUEST_ID_INVALID".into());
        }
        let rows = self.db.query(
            &format!("{COLUMNS} AND request_id=?"),
            &[json!(self.binding.service_store_id), json!(request_id)],
        )?;
        let mut turns = self.decode_turns(rows.into_iter())?;
        match turns.len() {
            0 => Ok(None),
            1 => Ok(Some(turns.remove(0))),
            _ => Err("OPENCODE_JOURNAL_CORRUPT".into()),
        }
    }

    pub fn active_turn(&self, local_session_id: &str) -> Result<Option<StoredTurn>> {
        if !wire::uuid(local_session_id) {
            return Err("OPENCODE_SESSION_SCOPE_INVALID".into());
        }
        let rows = self.db.query(
            &format!(
                "{COLUMNS} AND local_session_id=? AND phase IN (0,1) ORDER BY request_id LIMIT 2"
            ),
            &[
                json!(self.binding.service_store_id),
                json!(local_session_id),
            ],
        )?;
        let mut rows = self.decode_turns(rows.into_iter())?;
        match rows.len() {
            0 => Ok(None),
            1 => Ok(Some(rows.remove(0))),
            _ => Err("OPENCODE_TURN_BUSY".into()),
        }
    }

    /// 旧代未收到受理回执的 POST 不能重放，重启后统一转为待对账。
    pub fn recover_pending_turns(&mut self, limit: u16) -> Result<Vec<StoredTurn>> {
        if !(1..=256).contains(&limit) {
            return Err("OPENCODE_TURN_PAGE_INVALID".into());
        }
        self.db.transaction(|db| {
            let epoch = self.current_epoch(db)?;
            let rows = db.query(
                &format!("{COLUMNS} AND phase=0 AND run_epoch<>? ORDER BY request_id LIMIT ?"),
                &[
                    json!(self.binding.service_store_id),
                    json!(epoch),
                    json!(limit),
                ],
            )?;
            let mut result = Vec::new();
            for row in rows {
                let mut stored = self.decode_turn(row)?;
                let TurnState::Prepared(intent) = stored.state else {
                    return Err("OPENCODE_JOURNAL_CORRUPT".into());
                };
                stored.state = TurnState::Unknown(intent);
                db.run(
                    "UPDATE turn_record SET phase=2 WHERE store_id=? AND request_id=? AND phase=0",
                    &[
                        json!(self.binding.service_store_id),
                        json!(stored_turn_request(&stored.state)),
                    ],
                )?;
                durable::changed_one(db)?;
                result.push(stored);
            }
            Ok(result)
        })
    }

    pub fn turn_accepted(&mut self, request_id: &str) -> Result<()> {
        self.transition_turn(request_id, 0, 1)
    }

    pub fn turn_unknown(&mut self, request_id: &str) -> Result<()> {
        self.transition_turn(request_id, 0, 2)
    }

    /// 只有回读确认该消息已有完整助手结果后才允许完成。
    pub fn turn_completed(&mut self, request_id: &str) -> Result<()> {
        self.transition_turn(request_id, 1, 3)
    }

    fn transition_turn(&mut self, request_id: &str, from: i64, to: i64) -> Result<()> {
        self.db.transaction(|db| {
            let epoch = self.current_epoch(db)?;
            db.run("UPDATE turn_record SET phase=? WHERE store_id=? AND request_id=? AND phase=? AND run_epoch=?",
                &[json!(to), json!(self.binding.service_store_id), json!(request_id), json!(from), json!(epoch)])?;
            durable::changed_one(db)
        })
    }

    fn decode_turns(&self, rows: impl Iterator<Item = Vec<Value>>) -> Result<Vec<StoredTurn>> {
        rows.map(|row| {
            let [request, local, epoch, phase, record, message]: [Value; 6] = row
                .try_into()
                .map_err(|_| "OPENCODE_JOURNAL_CORRUPT".to_owned())?;
            let intent: TurnIntent = serde_json::from_value(
                wire::parse(request_text(&record)?.as_bytes(), 4096)
                    .map_err(|_| "OPENCODE_JOURNAL_CORRUPT".to_owned())?,
            )
            .map_err(|_| "OPENCODE_JOURNAL_CORRUPT".to_owned())?;
            intent.validate()?;
            if request.as_str() != Some(intent.request_id.as_str())
                || local.as_str() != Some(intent.local_session_id.as_str())
                || message.as_str() != Some(intent.message_id.as_str())
                || self
                    .binding
                    .session_scope(&intent.local_session_id)
                    .local_project_id
                    != self.binding.local_project_id
            {
                return Err("OPENCODE_JOURNAL_CORRUPT".into());
            }
            if !wire::uuid(request_text(&epoch)?) {
                return Err("OPENCODE_JOURNAL_CORRUPT".into());
            }
            let state = match phase.as_i64() {
                Some(0) => TurnState::Prepared(intent),
                Some(1) => TurnState::Accepted(intent),
                Some(2) => TurnState::Unknown(intent),
                Some(3) => TurnState::Completed(intent),
                _ => return Err("OPENCODE_JOURNAL_CORRUPT".into()),
            };
            Ok(StoredTurn {
                run_epoch: request_text(&epoch)?.into(),
                state,
            })
        })
        .collect()
    }

    fn decode_turn(&self, row: Vec<Value>) -> Result<StoredTurn> {
        self.decode_turns(std::iter::once(row))?
            .pop()
            .ok_or_else(|| "OPENCODE_JOURNAL_CORRUPT".into())
    }
}

fn request_text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .ok_or_else(|| "OPENCODE_JOURNAL_CORRUPT".into())
}

fn stored_turn_request(state: &TurnState) -> &str {
    match state {
        TurnState::Prepared(v)
        | TurnState::Accepted(v)
        | TurnState::Unknown(v)
        | TurnState::Completed(v) => &v.request_id,
    }
}
