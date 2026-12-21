//! 宿主回调持久化。此模块既不持有模型配置，也不发起网络请求。

use super::*;

impl AndroidTurnJournal {
    /// 旧接口兼容：历史模型代理携带的助手 ID 不具备发布效力。只有 worker 已提交回执提供该 ID。
    pub fn finish_model(&mut self, key: &ModelKey, result: &ModelResult) -> Result<TurnSummary> {
        result.validate()?;
        self.record_model_result(key, &result.proposal_json, &result.result_hash)
    }

    /// 提案正文和摘要均来自宿主 broker；不接收 worker 预先指定的助手 ID。
    pub fn record_model_result(
        &mut self,
        key: &ModelKey,
        proposal_json: &str,
        result_hash: &str,
    ) -> Result<TurnSummary> {
        let bytes = checked_bytes(proposal_json, result_hash)?;
        self.db.transaction(|_| {
            self.check_key(key)?;
            self.store_result(key, &bytes, result_hash)?;
            // 此时仅 broker 成功，等待已提交助手消息。终态重放不会额外登记事件。
            self.summary(&key.turn_id)
        })
    }

    /// 有可核用量时与原结果同事务登记，以便进程退出后仍能独立对账。
    pub fn record_model_response(
        &mut self,
        key: &ModelKey,
        proposal_json: &str,
        result_hash: &str,
        usage: &Value,
    ) -> Result<TurnSummary> {
        self.record_response(key, proposal_json, result_hash, usage, None)
    }

    /// 只接受已解析的供应商响应 id。任务号不替代 providerReceiptRef，不接收原始响应或请求头。
    pub fn record_provider_response(
        &mut self,
        key: &ModelKey,
        proposal_json: &str,
        result_hash: &str,
        usage: &Value,
        provider_id: &str,
    ) -> Result<TurnSummary> {
        validate_provider_id(provider_id)?;
        if !usage["providerReceiptRef"].as_str().is_some_and(uuid_text) {
            return Err(wire::INVALID_REQUEST.into());
        }
        self.record_response(key, proposal_json, result_hash, usage, Some(provider_id))
    }

    fn record_response(
        &mut self,
        key: &ModelKey,
        proposal_json: &str,
        result_hash: &str,
        usage: &Value,
        provider_id: Option<&str>,
    ) -> Result<TurnSummary> {
        let bytes = checked_bytes(proposal_json, result_hash)?;
        self.db.transaction(|db| {
            self.check_key(key)?;
            self.store_result(key, &bytes, result_hash)?;
            self.update_usage(key, usage)?;
            if let Some(id) = provider_id {
                // 任务号、回执引用、用量与原文必须一起提交。不同任务或跨轮复用同一回执均整笔回滚。
                db.run(
                    "INSERT INTO turn_provider_task(store_id,turn_id,receipt_ref,provider_id)
                    VALUES(?,?,?,?) ON CONFLICT DO NOTHING",
                    &[
                        self.slot(),
                        json!(key.turn_id),
                        usage["providerReceiptRef"].clone(),
                        json!(id),
                    ],
                )?;
                if self.provider_task(key, usage)?.as_deref() != Some(id) {
                    return Err(wire::CONFLICT.into());
                }
            }
            self.settle(key)?;
            self.summary(&key.turn_id)
        })
    }

    fn provider_task(&self, key: &ModelKey, usage: &Value) -> Result<Option<String>> {
        let rows = self.db.query(
            "SELECT receipt_ref,provider_id FROM turn_provider_task WHERE store_id=? AND turn_id=?",
            &self.ids(key),
        )?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] if row[0] == usage["providerReceiptRef"] => {
                let id = text(&row[1])?;
                validate_provider_id(&id)?;
                Ok(Some(id))
            }
            _ => Err(wire::CONFLICT.into()),
        }
    }

    fn store_result(&self, key: &ModelKey, bytes: &[u8], result_hash: &str) -> Result<()> {
        let (model, previous) = self.model(key)?;
        if let Some(old) = previous {
            if old != bytes {
                return Err(wire::CONFLICT.into());
            }
            return Ok(());
        }
        if !matches!(model.phase, ModelPhase::InFlight | ModelPhase::NeedsConfirmation)
            || self.start_generation(key)?.is_none()
        {
            return Err(wire::CONFLICT.into());
        }
        // 迟到的同号结果是结算证据，停止或断线绝不能把已经发出的请求改写成未发出。
        self.db.run_blob_bounded("UPDATE turn_broker SET model_phase='succeeded',outbound='accepted',
            active_slot=CASE WHEN stopped=1 THEN NULL ELSE active_slot END,
            result_hash=?,result_bytes=? WHERE store_id=? AND turn_id=? AND outbound IN ('possible','accepted')",
            &[json!(result_hash), Value::Null, self.slot(), json!(key.turn_id)], 2, bytes, MAX_PIPE_BYTES)?;
        changed(&self.db)
    }

    /// 仅供受信宿主补记原供应商回执。已确认费用、计数和原凭证不可被后到回调覆盖。
    pub fn record_usage(&mut self, key: &ModelKey, usage: &Value) -> Result<TurnSummary> {
        self.db.transaction(|_| {
            self.check_key(key)?;
            self.update_usage(key, usage)?;
            self.settle(key)?;
            self.summary(&key.turn_id)
        })
    }

    fn update_usage(&self, key: &ModelKey, usage: &Value) -> Result<()> {
        validate_usage(usage)?;
        let (old, outbound) = self.usage(key)?;
        if old == *usage {
            return Ok(());
        }
        // 受管付费计划不能通过回调将未报告账单降为“不适用”。
        if usage["billingState"] == "not_applicable"
            && scalar(
                &self.db,
                "SELECT EXISTS(SELECT 1 FROM turn_broker WHERE store_id=? AND turn_id=? AND payer='provider_account')",
                &self.ids(key),
            )? != 0
        {
            return Err(wire::CONFLICT.into());
        }
        if outbound == "none"
            || [
                "inputTokens",
                "outputTokens",
                "currency",
                "actualMinorUnits",
                "providerReceiptRef",
            ]
            .iter()
            .any(|field| !old[*field].is_null() && old[*field] != usage[*field])
            || !matches!(
                (old["billingState"].as_str(), usage["billingState"].as_str()),
                (
                    Some("unreported"),
                    Some("unreported" | "pending" | "settled" | "not_applicable")
                ) | (Some("pending"), Some("pending" | "settled"))
                    | (Some("not_applicable"), Some("not_applicable"))
                    | (Some("settled"), Some("settled"))
            )
        {
            return Err(wire::CONFLICT.into());
        }
        self.db.run(
            "UPDATE turn_broker SET usage_json=? WHERE store_id=? AND turn_id=?",
            &[json!(usage.to_string()), self.slot(), json!(key.turn_id)],
        )
    }

    fn usage(&self, key: &ModelKey) -> Result<(Value, String)> {
        let rows = self.db.query(
            "SELECT usage_json,outbound FROM turn_broker WHERE store_id=? AND turn_id=?",
            &self.ids(key),
        )?;
        let [row] = rows.as_slice() else {
            return Err(wire::UNAVAILABLE.into());
        };
        let usage = strict::parse(text(&row[0])?.as_bytes(), 2048).map_err(|_| wire::UNAVAILABLE)?;
        validate_usage(&usage)?;
        Ok((usage, text(&row[1])?))
    }

    /// 账单进行中或尚未报告时，原模型结果和助手消息仍可保留，但整轮必须等待确认。
    pub(super) fn settle(&self, key: &ModelKey) -> Result<()> {
        let rows = self.db.query(
            "SELECT task FROM turn_publication WHERE store_id=? AND turn_id=?",
            &self.ids(key),
        )?;
        if rows.len() != 2 {
            if self.model(key)?.0.phase == ModelPhase::Failed {
                return self.settle_failure(key);
            }
            return Ok(());
        }
        let (usage, _) = self.usage(key)?;
        let phase = if matches!(usage["billingState"].as_str(), Some("not_applicable" | "settled")) {
            "succeeded"
        } else {
            "needs_confirmation"
        };
        self.transition(key, phase)
    }

    /// 只有宿主确认失联或无法查证实际提交结果时调用。普通 read 永远不发起恢复副作用。
    pub fn mark_model_unknown(&mut self, key: &ModelKey) -> Result<TurnSummary> {
        self.check_key(key)?;
        if self.fresh.as_ref() == Some(&key.turn_id) {
            self.fresh = None;
        }
        self.db.transaction(|db| {
            self.check_key(key)?;
            db.run(
                "UPDATE turn_broker SET model_phase='needs_confirmation',
                active_slot=CASE WHEN stopped=1 THEN NULL ELSE active_slot END
                WHERE store_id=? AND turn_id=? AND model_phase='in_flight'",
                &self.ids(key),
            )?;
            if scalar(db, "SELECT changes()", &[])? == 1 {
                self.transition(key, "needs_confirmation")?;
            }
            self.summary(&key.turn_id)
        })
    }

    /// 已由供应商证实的失败才可记 failed。超时、丢包、进程退出应走 mark_model_unknown。
    pub fn mark_model_failed(&mut self, key: &ModelKey) -> Result<TurnSummary> {
        self.db.transaction(|db| {
            self.check_key(key)?;
            let (model, _) = self.model(key)?;
            if model.phase != ModelPhase::Failed {
                if !matches!(model.phase, ModelPhase::InFlight | ModelPhase::NeedsConfirmation) {
                    return Err(wire::CONFLICT.into());
                }
                db.run("UPDATE turn_broker SET model_phase='failed',active_slot=CASE WHEN stopped=1 THEN NULL ELSE active_slot END
                    WHERE store_id=? AND turn_id=?", &self.ids(key))?;
            }
            self.settle_failure(key)?;
            self.summary(&key.turn_id)
        })
    }

    fn settle_failure(&self, key: &ModelKey) -> Result<()> {
        let (usage, _) = self.usage(key)?;
        if matches!(usage["billingState"].as_str(), Some("settled" | "not_applicable")) {
            self.transition(key, "failed")
        } else {
            self.transition(key, "needs_confirmation")
        }
    }

    /// 按原号只读 broker，相同响应可经新 epoch 重取，拆包时仍须复核原始字节摘要。
    pub fn read_model(&self, key: &ModelKey) -> Result<(ModelSummary, ModelPage)> {
        self.db.transaction(|_| {
            self.check_key(key)?;
            let (summary, raw) = self.model(key)?;
            let Some(bytes) = raw else {
                return Ok((summary, ModelPage::None));
            };
            let proposal_json = decode_result(&bytes)?;
            let page = if proposal_json.chars().count() <= MAX_PROPOSAL_CHARS {
                ModelPage::Inline { proposal_json }
            } else {
                ModelPage::Pipe {
                    bytes: bytes.len(),
                    sha256: digest(&bytes),
                }
            };
            Ok((summary, page))
        })
    }

    pub fn read_model_bytes(&self, key: &ModelKey) -> Result<Vec<u8>> {
        self.db.transaction(|_| {
            self.check_key(key)?;
            self.model(key)?.1.ok_or_else(|| wire::NOT_FOUND.into())
        })
    }

    /// 私有宿主回执，不经 AIDL 向隔离进程披露账单、凭证或原始输入。
    pub fn broker_receipt(&self, key: &ModelKey) -> Result<Value> {
        self.db.transaction(|_| {
            self.check_key(key)?;
            let (summary, _) = self.model(key)?;
            let (usage, outbound) = self.usage(key)?;
            let provider_id = self.provider_task(key, &usage)?;
            let mut result = json!({
                "schema":"gg-android-opencode-model-receipt/1",
                "turnId":key.turn_id,"startRequestId":key.start_request_id,"planHash":key.plan_hash,
                "modelCallId":key.model_call_id,"inputHash":key.input_hash,
                "dispatchState":summary.phase.as_str(),"outbound":outbound,"resultHash":summary.result_hash,
                "usage":usage,
            });
            // 仅宿主私有查询附加任务号，旧回执维持原样。不可将扩展投影发给隔离进程。
            if let Some(id) = provider_id {
                result["providerId"] = json!(id);
            }
            Ok(result)
        })
    }

    pub(super) fn model(&self, key: &ModelKey) -> Result<(ModelSummary, Option<Vec<u8>>)> {
        let ids = self.ids(key);
        let rows = self.db.query(
            "SELECT model_phase,result_hash FROM turn_broker WHERE store_id=? AND turn_id=?",
            &ids,
        )?;
        let [row] = rows.as_slice() else {
            return Err(wire::UNAVAILABLE.into());
        };
        let phase = ModelPhase::parse(&text(&row[0])?).ok_or(wire::UNAVAILABLE)?;
        let result_hash = row[1].as_str().map(str::to_owned);
        if (phase == ModelPhase::Succeeded) != result_hash.is_some() {
            return Err(wire::UNAVAILABLE.into());
        }
        let bytes = if let Some(hash) = &result_hash {
            let raw = self
                .db
                .read_blob_bounded(
                    "SELECT result_bytes FROM turn_broker WHERE store_id=? AND turn_id=?",
                    &ids,
                    MAX_PIPE_BYTES,
                )?
                .ok_or(wire::UNAVAILABLE)?;
            if digest(&raw) != *hash {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
            Some(raw)
        } else {
            None
        };
        Ok((
            ModelSummary {
                key: key.clone(),
                phase,
                result_hash,
            },
            bytes,
        ))
    }
}

// 同网络回执的 256 字节上限。仅允许任务标识符，拒绝明显的密钥、正文、URL 和控制符。
fn validate_provider_id(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 256
        || value.to_ascii_lowercase().starts_with("sk-")
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(())
}

pub(super) fn checked_bytes(proposal: &str, hash: &str) -> Result<Vec<u8>> {
    if proposal.is_empty() || proposal.contains('\0') {
        return Err(wire::INVALID_REQUEST.into());
    }
    if proposal.len() > MAX_PIPE_BYTES {
        return Err(wire::LIMIT.into());
    }
    let raw = encode(&json!({"proposalJson":proposal}))?;
    if raw.len() > MAX_PIPE_BYTES {
        return Err(wire::LIMIT.into());
    }
    if digest(&raw) != hash {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    Ok(raw)
}

fn decode_result(bytes: &[u8]) -> Result<String> {
    let value = strict::parse(bytes, MAX_PIPE_BYTES).map_err(|_| wire::UNAVAILABLE)?;
    let proposal = text(&value["proposalJson"])?;
    if checked_bytes(&proposal, &digest(bytes))? != bytes {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    Ok(proposal)
}

pub(super) fn empty_usage(self_managed: bool) -> Value {
    json!({"inputTokens":null,"outputTokens":null,"currency":null,"actualMinorUnits":null,
           "billingState":if self_managed { "not_applicable" } else { "unreported" },
           "providerReceiptRef":null})
}

pub(super) fn validate_usage(usage: &Value) -> Result<()> {
    strict::shape(
        usage,
        &[
            "inputTokens",
            "outputTokens",
            "currency",
            "actualMinorUnits",
            "billingState",
            "providerReceiptRef",
        ],
    )
    .map_err(|_| wire::INVALID_REQUEST)?;
    for name in ["inputTokens", "outputTokens", "actualMinorUnits"] {
        if !usage[name].is_null() && !strict::u64_string(&usage[name]).is_ok_and(|n| i64::try_from(n).is_ok())
        {
            return Err(wire::INVALID_REQUEST.into());
        }
    }
    let settled = usage["billingState"] == "settled";
    if !matches!(
        usage["billingState"].as_str(),
        Some("not_applicable" | "unreported" | "pending" | "settled")
    ) || settled == usage["actualMinorUnits"].is_null()
        || (settled && (usage["currency"].is_null() || usage["providerReceiptRef"].is_null()))
        || (!usage["currency"].is_null()
            && !usage["currency"]
                .as_str()
                .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase())))
        || (!usage["providerReceiptRef"].is_null()
            && !usage["providerReceiptRef"].as_str().is_some_and(uuid_text))
    {
        return Err(wire::INVALID_REQUEST.into());
    }
    Ok(())
}
