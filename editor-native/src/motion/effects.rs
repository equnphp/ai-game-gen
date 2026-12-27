//! 单局单角色的效果匹配；调用方在运行候选提交成功后再替换已发布状态。
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const INVALID: &str = "MOVE_EFFECT_INVALID";
const CONFLICT: &str = "MOVE_EFFECT_CONFLICT";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    SetOpen { gate_id: String, open: bool },
    Signal(String),
    Checkpoint(String),
    Transfer(String),
    Complete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effect {
    pub flow_id: String,
    /// 对应输入事件从零开始的序号；同一事件匹配的多个流程共享该序号。
    pub ordinal: u32,
    pub action: Action,
}

#[derive(Clone, Debug)]
struct Rule {
    id: String,
    source: String,
    event: String,
    once: bool,
    action: Action,
}

#[derive(Clone, Debug)]
struct Rules {
    flows: Vec<Rule>,
    // 仅用来源角色核事件类型；禁用或开门后的真实事件由运行层判定。
    sources: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
struct Watermarks {
    once: BTreeSet<usize>,
    entries: BTreeMap<usize, u64>,
}

/// clone 只增加引用计数；冲突或无匹配时不复制规则和已提交水位。
#[derive(Clone, Debug)]
pub struct Effects {
    rules: Arc<Rules>,
    watermarks: Arc<Watermarks>,
}

fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
        && b.iter().enumerate().all(|(i, &v)| {
            [8, 13, 18, 23].contains(&i) || v.is_ascii_digit() || (b'a'..=b'f').contains(&v)
        })
}

fn id(value: &Value) -> Result<&str, &'static str> {
    value.as_str().filter(|s| valid_id(s)).ok_or(INVALID)
}

fn text(value: &Value) -> Result<&str, &'static str> {
    value
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.trim() == *s
                && s.chars().count() <= 80
                && !s.chars().any(char::is_control)
        })
        .ok_or(INVALID)
}

fn event_allowed(role: &str, event: &str) -> bool {
    match role {
        "sensor" => matches!(event, "enter" | "exit"),
        "solid" | "gate" => matches!(event, "contactBegin" | "contactEnd"),
        _ => false,
    }
}

impl Effects {
    /// 读取已采用正文的流程并固定角色；该类型不写工程或触发外部效果。
    pub fn new(body: &Value, actor_id: &str) -> Result<Self, &'static str> {
        let actors = body["actors"].as_object().ok_or(INVALID)?;
        let shapes = body["shapes"].as_object().ok_or(INVALID)?;
        let anchors = body["anchors"].as_object().ok_or(INVALID)?;
        let zones = body["zones"].as_object().ok_or(INVALID)?;
        let flows = body["flows"].as_object().ok_or(INVALID)?;
        if !valid_id(actor_id)
            || !actors.get(actor_id).is_some_and(Value::is_object)
            || actors.is_empty()
            || actors.len() > 8
            || shapes.len() > 512
            || anchors.len() > 64
            || zones.is_empty()
            || zones.len() > 4
            || flows.is_empty()
            || flows.len() > 128
        {
            return Err(INVALID);
        }
        let mut sources = BTreeMap::new();
        for (shape_id, shape) in shapes {
            if !valid_id(shape_id) || !shape.is_object() {
                return Err(INVALID);
            }
            let role = shape["role"].as_str().ok_or(INVALID)?;
            if !matches!(role, "sensor" | "solid" | "gate" | "decor") {
                return Err(INVALID);
            }
            sources.insert(shape_id.clone(), role.to_owned());
        }
        let mut rules = Vec::new();
        for (flow_id, flow) in flows {
            if !valid_id(flow_id) {
                return Err(INVALID);
            }
            let flow_actor = id(&flow["actorId"])?;
            if !actors.get(flow_actor).is_some_and(Value::is_object) {
                return Err(INVALID);
            }
            let source = id(&flow["sourceId"])?;
            let shape = shapes.get(source).ok_or(INVALID)?;
            let source_zone = id(&shape["zoneId"])?;
            if !zones.get(source_zone).is_some_and(Value::is_object) {
                return Err(INVALID);
            }
            let role = shape["role"].as_str().ok_or(INVALID)?;
            let event = flow["event"].as_str().ok_or(INVALID)?;
            if !event_allowed(role, event) {
                return Err(INVALID);
            }
            let responses = shape["responses"].as_object().ok_or(INVALID)?;
            let response = responses
                .get(flow_actor)
                .unwrap_or(&shape["defaultResponse"])
                .as_str()
                .ok_or(INVALID)?;
            if response != if role == "sensor" { "trigger" } else { "block" } {
                return Err(INVALID);
            }
            let once = match flow["repeat"].as_str() {
                Some("once") => true,
                Some("perEntry") => false,
                _ => return Err(INVALID),
            };
            let action_value = &flow["action"];
            let action_fields = action_value.as_object().ok_or(INVALID)?;
            let action = match action_value["type"].as_str() {
                Some("setOpen") if action_fields.len() == 3 => {
                    let gate_id = id(&action_value["gateId"])?;
                    if shapes
                        .get(gate_id)
                        .is_none_or(|gate| gate["role"] != "gate")
                    {
                        return Err(INVALID);
                    }
                    Action::SetOpen {
                        gate_id: gate_id.to_owned(),
                        open: action_value["open"].as_bool().ok_or(INVALID)?,
                    }
                }
                Some("signal") if action_fields.len() == 2 => {
                    Action::Signal(text(&action_value["label"])?.to_owned())
                }
                Some("checkpoint") if action_fields.len() == 2 => {
                    let anchor_id = id(&action_value["anchorId"])?;
                    let anchor = anchors.get(anchor_id).ok_or(INVALID)?;
                    if anchor["role"] != "checkpoint" || anchor["zoneId"] != source_zone {
                        return Err(INVALID);
                    }
                    Action::Checkpoint(anchor_id.to_owned())
                }
                Some("transfer") if action_fields.len() == 2 => {
                    let anchor_id = id(&action_value["arrivalId"])?;
                    let anchor = anchors.get(anchor_id).ok_or(INVALID)?;
                    let target_zone = id(&anchor["zoneId"])?;
                    if anchor["role"] != "arrival"
                        || target_zone == source_zone
                        || !zones.get(target_zone).is_some_and(Value::is_object)
                    {
                        return Err(INVALID);
                    }
                    Action::Transfer(anchor_id.to_owned())
                }
                Some("complete") if action_fields.len() == 1 => Action::Complete,
                _ => return Err(INVALID),
            };
            if flow_actor == actor_id {
                rules.push(Rule {
                    id: flow_id.clone(),
                    source: source.to_owned(),
                    event: event.to_owned(),
                    once,
                    action,
                });
            }
        }
        // 无论 JSON 对象的存储顺序或 preserve_order 配置如何，流程均按 UUID 字节序匹配。
        rules.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(Self {
            rules: Arc::new(Rules {
                flows: rules,
                sources,
            }),
            watermarks: Arc::new(Watermarks::default()),
        })
    }

    /// 磁盘只保存作者流程的稳定 ID，规则表的内存下标不能跨运行实例。
    pub(super) fn saved_flows(&self) -> (BTreeSet<String>, BTreeMap<String, u64>) {
        let flow = |i: &usize| self.rules.flows[*i].id.clone();
        (
            self.watermarks.once.iter().map(flow).collect(),
            self.watermarks
                .entries
                .iter()
                .map(|(i, n)| (flow(i), *n))
                .collect(),
        )
    }

    // 只在重新从固定正文编出的当前角色规则上接纳消耗记录。不能通过回放事件来恢复。
    pub(super) fn restore_flows(
        &mut self,
        epochs: &BTreeMap<String, u64>,
        once: &BTreeSet<String>,
        entries: &BTreeMap<String, u64>,
    ) -> Result<(), &'static str> {
        let mut restored = Watermarks::default();
        for (index, rule) in self.rules.flows.iter().enumerate() {
            if once.contains(&rule.id) {
                if !rule.once || !epochs.contains_key(&rule.source) {
                    return Err(INVALID);
                }
                restored.once.insert(index);
            }
            if let Some(&n) = entries.get(&rule.id) {
                if rule.once || n == 0 || epochs.get(&rule.source).is_none_or(|&last| n > last) {
                    return Err(INVALID);
                }
                restored.entries.insert(index, n);
            }
        }
        if restored.once.len() != once.len() || restored.entries.len() != entries.len() {
            return Err(INVALID);
        }
        self.watermarks = Arc::new(restored);
        Ok(())
    }

    pub(super) fn applied(&self) -> impl Iterator<Item = (&str, &Action)> {
        self.watermarks
            .once
            .iter()
            .chain(self.watermarks.entries.keys())
            .map(|&i| {
                let rule = &self.rules.flows[i];
                (rule.source.as_str(), &rule.action)
            })
    }

    /// 输入事件已经排序。每个候选先暂存水位；整批无冲突后才推进。
    pub fn apply(&mut self, events: &[(&str, &str, u64)]) -> Result<Vec<Effect>, &'static str> {
        if events.len() > u32::MAX as usize {
            return Err(INVALID);
        }
        let mut once = BTreeSet::new();
        let mut entries = BTreeMap::new();
        let mut gates = BTreeMap::<&str, bool>::new();
        let mut checkpoint: Option<&str> = None;
        let mut terminal: Option<&Action> = None;
        let mut output = Vec::new();
        for (ordinal, &(source, event, epoch)) in events.iter().enumerate() {
            // 事件序号每批从零计数，接触代次则由来源从一开始递增。
            if epoch == 0 {
                return Err(INVALID);
            }
            let role = self.rules.sources.get(source).ok_or(INVALID)?;
            if !event_allowed(role, event) {
                return Err(INVALID);
            }
            for (index, rule) in self.rules.flows.iter().enumerate() {
                if rule.source != source || rule.event != event {
                    continue;
                }
                if rule.once {
                    if self.watermarks.once.contains(&index) || !once.insert(index) {
                        continue;
                    }
                } else {
                    // 每个来源的接触代次递增；只存流程最高值，旧事件不能再次发奖。
                    if self
                        .watermarks
                        .entries
                        .get(&index)
                        .is_some_and(|&last| epoch <= last)
                        || entries.get(&index).is_some_and(|&last| epoch <= last)
                    {
                        continue;
                    }
                    entries.insert(index, epoch);
                }
                let mut emit = true;
                match &rule.action {
                    Action::SetOpen { gate_id, open } => {
                        if gates
                            .insert(gate_id.as_str(), *open)
                            .is_some_and(|prior| prior != *open)
                        {
                            return Err(CONFLICT);
                        }
                    }
                    Action::Checkpoint(anchor) => {
                        if let Some(previous) = checkpoint {
                            if previous != anchor.as_str() {
                                return Err(CONFLICT);
                            }
                            // 同检查点只发布一次，但每条命中流程都保留自己的去重水位。
                            emit = false;
                        } else {
                            checkpoint = Some(anchor);
                        }
                    }
                    Action::Transfer(_) | Action::Complete => {
                        if terminal.is_some_and(|prior| prior != &rule.action) {
                            return Err(CONFLICT);
                        }
                        // 同一终态只结算一次。多个来源的去重水位仍在同一事务更新。
                        emit = terminal.is_none();
                        terminal = Some(&rule.action);
                    }
                    _ => (),
                }
                if emit {
                    output.push(Effect {
                        flow_id: rule.id.clone(),
                        ordinal: ordinal as u32,
                        action: rule.action.clone(),
                    });
                }
            }
        }
        // 检查点必须先于本批终态生效；保留原始事件序号供调用方追溯。
        if let (Some(saved), Some(end)) = (
            output
                .iter()
                .position(|effect| matches!(&effect.action, Action::Checkpoint(_))),
            output.iter().position(|effect| {
                matches!(&effect.action, Action::Transfer(_) | Action::Complete)
            }),
        ) {
            if saved > end {
                let effect = output.remove(saved);
                output.insert(end, effect);
            }
        }
        if !once.is_empty() || !entries.is_empty() {
            let committed = Arc::make_mut(&mut self.watermarks);
            committed.once.extend(once);
            committed.entries.extend(entries);
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ACTOR: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";
    const ZONE: &str = "33333333-3333-4333-8333-333333333333";
    const ZONE2: &str = "44444444-4444-4444-8444-444444444444";
    const SENSOR1: &str = "55555555-5555-4555-8555-555555555555";
    const SENSOR2: &str = "66666666-6666-4666-8666-666666666666";
    const GATE: &str = "77777777-7777-4777-8777-777777777777";
    const FLOW1: &str = "88888888-8888-4888-8888-888888888888";
    const FLOW2: &str = "99999999-9999-4999-8999-999999999999";
    const FLOW3: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const ARRIVAL: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    const CHECKPOINT1: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    const CHECKPOINT2: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";

    fn flow(actor: &str, source: &str, repeat: &str, action: Value) -> Value {
        json!({"actorId":actor,"sourceId":source,"event":"enter","repeat":repeat,"action":action})
    }
    fn body() -> Value {
        json!({"actors":{(ACTOR):{},(OTHER):{}},"zones":{(ZONE):{},(ZONE2):{}},
            "anchors":{(ARRIVAL):{"role":"arrival","zoneId":ZONE2},
                (CHECKPOINT1):{"role":"checkpoint","zoneId":ZONE},
                (CHECKPOINT2):{"role":"checkpoint","zoneId":ZONE}},
            "shapes":{
                (SENSOR1):{"role":"sensor","zoneId":ZONE,"responses":{},"defaultResponse":"trigger"},
                (SENSOR2):{"role":"sensor","zoneId":ZONE,"responses":{},"defaultResponse":"trigger"},
                (GATE):{"role":"gate","zoneId":ZONE,"responses":{},"defaultResponse":"block"}},
            "flows":{
                (FLOW2):flow(ACTOR,SENSOR1,"perEntry",json!({"type":"signal","label":"重复"})),
                (FLOW1):flow(ACTOR,SENSOR1,"once",json!({"type":"signal","label":"一次"})),
                (FLOW3):flow(OTHER,SENSOR1,"perEntry",json!({"type":"signal","label":"另一角色"}))}})
    }

    #[test]
    fn simultaneous_same_finish_produces_only_one_completion() {
        let mut b = body();
        b["flows"][FLOW1] = flow(ACTOR, SENSOR1, "once", json!({"type":"complete"}));
        b["flows"][FLOW2] = flow(ACTOR, SENSOR2, "once", json!({"type":"complete"}));
        let mut state = Effects::new(&b, ACTOR).unwrap();
        let batch = [(SENSOR1, "enter", 1), (SENSOR2, "enter", 1)];
        let effects = state.apply(&batch).unwrap();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].action, Action::Complete);
        assert!(state.apply(&batch).unwrap().is_empty());
    }

    #[test]
    fn event_order_uuid_order_and_exact_dedup() {
        let mut state = Effects::new(&body(), ACTOR).unwrap();
        let result = state
            .apply(&[
                (SENSOR2, "enter", 7),
                (SENSOR1, "enter", 1),
                (SENSOR1, "enter", 1),
            ])
            .unwrap();
        assert_eq!(
            result,
            vec![
                Effect {
                    flow_id: FLOW1.into(),
                    ordinal: 1,
                    action: Action::Signal("一次".into())
                },
                Effect {
                    flow_id: FLOW2.into(),
                    ordinal: 1,
                    action: Action::Signal("重复".into())
                },
            ]
        );
        assert!(state.apply(&[(SENSOR1, "enter", 1)]).unwrap().is_empty());
        assert_eq!(
            state.apply(&[(SENSOR1, "enter", 2)]).unwrap(),
            vec![Effect {
                flow_id: FLOW2.into(),
                ordinal: 0,
                action: Action::Signal("重复".into())
            }]
        );
        assert!(state.apply(&[(SENSOR1, "enter", 1)]).unwrap().is_empty());
    }

    #[test]
    fn late_old_epoch_cannot_repeat_reward() {
        let mut state = Effects::new(&body(), ACTOR).unwrap();
        assert_eq!(state.apply(&[(SENSOR1, "enter", 1)]).unwrap().len(), 2);
        assert_eq!(state.apply(&[(SENSOR1, "enter", 4)]).unwrap().len(), 1);
        assert!(
            state
                .apply(&[(SENSOR1, "enter", 3), (SENSOR1, "enter", 4)])
                .unwrap()
                .is_empty()
        );
        assert_eq!(state.apply(&[(SENSOR1, "enter", 5)]).unwrap().len(), 1);
        assert_eq!(state.apply(&[(SENSOR1, "enter", 0)]), Err(INVALID));
    }

    #[test]
    fn conflicting_gate_writes_do_not_advance_watermarks() {
        let mut b = body();
        b["flows"][FLOW1] = flow(
            ACTOR,
            SENSOR1,
            "once",
            json!({"type":"setOpen","gateId":GATE,"open":true}),
        );
        b["flows"][FLOW2] = flow(
            ACTOR,
            SENSOR2,
            "once",
            json!({"type":"setOpen","gateId":GATE,"open":false}),
        );
        let mut state = Effects::new(&b, ACTOR).unwrap();
        assert_eq!(
            state.apply(&[(SENSOR1, "enter", 1), (SENSOR2, "enter", 1)]),
            Err(CONFLICT)
        );
        let result = state.apply(&[(SENSOR1, "enter", 1)]).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0].action,
            Action::SetOpen {
                gate_id: GATE.into(),
                open: true
            }
        );
        assert_eq!(state.apply(&[(SENSOR2, "enter", 1)]).unwrap().len(), 1);
    }

    #[test]
    fn conflict_does_not_consume_new_entry_epoch() {
        let mut b = body();
        b["flows"][FLOW1] = flow(
            ACTOR,
            SENSOR1,
            "perEntry",
            json!({"type":"setOpen","gateId":GATE,"open":true}),
        );
        b["flows"][FLOW2] = flow(
            ACTOR,
            SENSOR2,
            "perEntry",
            json!({"type":"setOpen","gateId":GATE,"open":false}),
        );
        let mut state = Effects::new(&b, ACTOR).unwrap();
        assert_eq!(state.apply(&[(SENSOR1, "enter", 1)]).unwrap().len(), 1);
        assert_eq!(
            state.apply(&[(SENSOR1, "enter", 2), (SENSOR2, "enter", 1)]),
            Err(CONFLICT)
        );
        assert_eq!(state.apply(&[(SENSOR1, "enter", 2)]).unwrap().len(), 1);
        assert_eq!(state.apply(&[(SENSOR2, "enter", 1)]).unwrap().len(), 1);
        assert!(
            state
                .apply(&[(SENSOR1, "enter", 1), (SENSOR1, "enter", 2)])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn checkpoint_precedes_terminal_and_duplicate_is_consumed() {
        let mut b = body();
        b["flows"][FLOW1] = flow(ACTOR, SENSOR1, "once", json!({"type":"complete"}));
        b["flows"][FLOW2] = flow(
            ACTOR,
            SENSOR2,
            "once",
            json!({"type":"checkpoint","anchorId":CHECKPOINT1}),
        );
        b["flows"][FLOW3] = flow(
            ACTOR,
            SENSOR2,
            "once",
            json!({"type":"checkpoint","anchorId":CHECKPOINT1}),
        );
        let mut state = Effects::new(&b, ACTOR).unwrap();
        let result = state
            .apply(&[(SENSOR1, "enter", 1), (SENSOR2, "enter", 1)])
            .unwrap();
        assert_eq!(
            result,
            vec![
                Effect {
                    flow_id: FLOW2.into(),
                    ordinal: 1,
                    action: Action::Checkpoint(CHECKPOINT1.into())
                },
                Effect {
                    flow_id: FLOW1.into(),
                    ordinal: 0,
                    action: Action::Complete
                },
            ]
        );
        assert!(
            state
                .apply(&[(SENSOR2, "enter", 1), (SENSOR1, "enter", 1)])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn checkpoint_also_precedes_transfer() {
        let mut b = body();
        b["flows"][FLOW1] = flow(
            ACTOR,
            SENSOR1,
            "once",
            json!({"type":"transfer","arrivalId":ARRIVAL}),
        );
        b["flows"][FLOW2] = flow(
            ACTOR,
            SENSOR2,
            "once",
            json!({"type":"checkpoint","anchorId":CHECKPOINT1}),
        );
        let mut state = Effects::new(&b, ACTOR).unwrap();
        let result = state
            .apply(&[(SENSOR1, "enter", 1), (SENSOR2, "enter", 1)])
            .unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].action, Action::Checkpoint(CHECKPOINT1.into()));
        assert_eq!(result[1].action, Action::Transfer(ARRIVAL.into()));
        assert_eq!((result[0].ordinal, result[1].ordinal), (1, 0));
    }

    #[test]
    fn conflicting_checkpoints_leave_all_flow_watermarks_unchanged() {
        let mut b = body();
        b["flows"][FLOW1] = flow(
            ACTOR,
            SENSOR1,
            "once",
            json!({"type":"checkpoint","anchorId":CHECKPOINT1}),
        );
        b["flows"][FLOW2] = flow(
            ACTOR,
            SENSOR2,
            "once",
            json!({"type":"checkpoint","anchorId":CHECKPOINT2}),
        );
        let mut state = Effects::new(&b, ACTOR).unwrap();
        assert_eq!(
            state.apply(&[(SENSOR1, "enter", 1), (SENSOR2, "enter", 1)]),
            Err(CONFLICT)
        );
        assert_eq!(
            state.apply(&[(SENSOR1, "enter", 1)]).unwrap()[0].action,
            Action::Checkpoint(CHECKPOINT1.into())
        );
        assert_eq!(
            state.apply(&[(SENSOR2, "enter", 1)]).unwrap()[0].action,
            Action::Checkpoint(CHECKPOINT2.into())
        );
    }

    #[test]
    fn conflicting_terminal_and_invalid_batch_leave_original_clone_untouched() {
        let mut b = body();
        b["flows"][FLOW1] = flow(ACTOR, SENSOR1, "once", json!({"type":"complete"}));
        b["flows"][FLOW2] = flow(
            ACTOR,
            SENSOR2,
            "once",
            json!({"type":"transfer","arrivalId":ARRIVAL}),
        );
        let original = Effects::new(&b, ACTOR).unwrap();
        let mut candidate = original.clone();
        assert_eq!(
            candidate.apply(&[(SENSOR1, "enter", 1), (SENSOR2, "enter", 2)]),
            Err(CONFLICT)
        );
        assert_eq!(
            candidate.apply(&[(SENSOR1, "enter", 1), ("bad", "enter", 1)]),
            Err(INVALID)
        );
        assert_eq!(
            candidate.apply(&[(SENSOR1, "enter", 1)]).unwrap()[0].action,
            Action::Complete
        );
        assert!(
            candidate
                .apply(&[(SENSOR1, "enter", 1)])
                .unwrap()
                .is_empty()
        );
        let mut independent = original.clone();
        assert_eq!(
            independent.apply(&[(SENSOR1, "enter", 1)]).unwrap()[0].action,
            Action::Complete
        );
    }

    #[test]
    fn invalid_actor_response_and_unknown_action_are_rejected() {
        assert!(Effects::new(&body(), "not-an-actor").is_err());
        let mut b = body();
        b["shapes"][SENSOR1]["responses"][ACTOR] = json!("ignore");
        assert!(Effects::new(&b, ACTOR).is_err());
        let mut b = body();
        b["flows"][FLOW1]["action"] = json!({"type":"script","code":"x"});
        assert!(Effects::new(&b, ACTOR).is_err());
    }
}
