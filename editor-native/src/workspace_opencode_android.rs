//! Android 聊天页的回执与原号查询。只展示宿主按消息 ID、父链和摘要核对过的纯文本。
use super::{ChatMessage, Editor, OpenCodePending, Speaker, Uuid, chat_panel::ChatPhase};
use gamegen_editor_native::opencode_agent::{
    Failure, Method, PROTOCOL_VERSION, Request, Submission,
};
use serde_json::Value;

impl Editor {
    pub(super) fn keep_original(&mut self, mut pending: OpenCodePending, code: String) {
        if let Some(original) = pending.original_request_id.take() {
            pending.request_id = original;
        }
        self.opencode_unconfirmed = Some(pending);
        self.show_opencode_failure(&Failure {
            code,
            outcome: Submission::SubmittedUnknown,
            retryable: false,
        });
    }

    pub(in crate::window) fn check_original(&mut self) {
        self.query_original(false);
    }
    pub(in crate::window) fn query_original(&mut self,close:bool) {
        if self.opencode_pending.is_some() {
            return;
        }
        let Some(mut query) = self.opencode_unconfirmed.clone() else {
            return;
        };
        let Some(project_id) = self.opencode_project else {
            return;
        };
        let original = query.request_id;
        query.original_request_id = Some(original);
        query.request_id = Uuid::new_v4();
        let request = Request {
            project_id,
            request_id: query.request_id,
            method: if close && !query.creating {
                Method::CloseOriginal{local_session_id:query.local_session_id,original_request_id:original}
            }else{Method::CheckOriginal {
                local_session_id: query.local_session_id,
                original_request_id: original,
                creating: query.creating,
            }},
        };
        match self
            .opencode
            .as_ref()
            .map(|controller| controller.submit(request))
        {
            Some(Ok(())) => self.opencode_pending = Some(query),
            _ => {
                self.opencode = None;
                self.opencode_capabilities = None;
                self.keep_original(query, "OPENCODE_HOST_UNAVAILABLE".into());
            }
        }
    }

    pub(super) fn finish_android_chat(
        &mut self,
        pending: OpenCodePending,
        reply: Result<Value, Failure>,
    ) {
        let value = match reply {
            Ok(value)
                if value["protocolVersion"] == PROTOCOL_VERSION
                    && value["requestId"] == pending.request_id.to_string()
                    && value["ok"] == true
                    && value["data"]["localSessionId"] == pending.local_session_id.to_string() =>
            {
                value
            }
            Ok(_) => return self.keep_original(pending, "OPENCODE_REPLY_INVALID".into()),
            Err(error)
                if pending.original_request_id.is_none()
                    && error.outcome == Submission::NotSubmitted =>
            {
                if let Some(text) = pending.text {
                    self.chat.set_input(text);
                }
                // 取消原生授权没有外发。草稿保留在输入框，不能显示成已发送或进入原号对账。
                if error.code == "OPENCODE_MODEL_CANCELLED" {
                    self.chat_messages.clear();
                    self.opencode_notice = None;
                    self.chat.set_phase(ChatPhase::Consult);
                    return;
                }
                if error.code == "OPENCODE_MODEL_GRANT_INVALID" {
                    self.chat_messages.clear();
                    self.chat.set_phase(ChatPhase::Offline);
                    let note = [
                        "Check the HTTPS address and model ID for your self-managed endpoint. The message was not sent.",
                        "请核对自管模型的 HTTPS 地址和模型 ID，本次未发送。",
                        "請核對自管模型的 HTTPS 位址及模型 ID，本次未傳送。",
                        "自己管理モデルの HTTPS アドレスとモデル ID を確認してください。未送信です。",
                        "직접 관리하는 모델의 HTTPS 주소와 모델 ID를 확인하세요. 전송하지 않았습니다.",
                        "Verifica la dirección HTTPS y el ID de tu modelo. No se envió el mensaje.",
                        "Vérifiez l’adresse HTTPS et l’identifiant du modèle autogéré. Message non envoyé.",
                    ][self.map_copy.locale()];
                    self.opencode_notice = Some((error.code, note.into()));
                    return;
                }
                return self.show_opencode_failure(&error);
            }
            Err(error) => return self.keep_original(pending, error.code),
        };
        let data = &value["data"];
        if pending.creating {
            if data["state"] != "known"
                || !data["upstreamSessionId"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("ses_"))
                || pending
                    .original_request_id
                    .is_some_and(|id| data["originalRequestId"] != id.to_string())
            {
                return self.keep_original(pending, "OPENCODE_CREATE_NEEDS_CONFIRMATION".into());
            }
            self.opencode_local_session = Some(pending.local_session_id);
            self.opencode_unconfirmed = None;
            if pending.original_request_id.is_some() {
                // 查询创建结果只恢复本地会话与草稿，绝不隐式启动模型。
                self.chat.set_input(pending.text.unwrap_or_default());
                self.chat.set_phase(ChatPhase::Consult);
                self.opencode_notice = None;
            } else {
                self.submit_opencode(pending.local_session_id, pending.text, false);
            }
            return;
        }

        let original = pending.original_request_id.unwrap_or(pending.request_id);
        if data["startRequestId"] != original.to_string() {
            return self.keep_original(pending, "OPENCODE_REPLY_INVALID".into());
        }
        if pending.original_request_id.is_some() && data["phase"]=="needs_confirmation" && data["closedLocally"]==true{
            self.opencode_unconfirmed=None;
            self.opencode_local_session=None;
            self.chat_messages.clear();
            self.opencode_notice=None;
            self.chat.set_phase(ChatPhase::Consult);
            self.recover_previous_play(original);
            return;
        }
        match data["phase"].as_str() {
            Some("succeeded")
                if data["assistantMessageId"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("msg_"))
                    && data["resultHash"]
                        .as_str()
                        .is_some_and(|hash| hash.starts_with("sha256:") && hash.len() == 71) => {}
            Some("cancelled" | "failed") => {
                self.opencode_unconfirmed = None;
                self.opencode_capabilities = None;
                self.chat.set_phase(ChatPhase::Offline);
                let code = if data["phase"] == "cancelled" {
                    "OPENCODE_CANCELLED"
                } else {
                    "OPENCODE_MODEL_GENERATION_FAILED"
                };
                self.opencode_notice =
                    Some((code.into(), self.map_copy.t("chat.error.model").into()));
                self.recover_previous_play(original);
                return;
            }
            _ => return self.keep_original(pending, "OPENCODE_TURN_NEEDS_CONFIRMATION".into()),
        }
        if pending.original_request_id.is_none() {
            // 发送回执只有状态。再按原号回读一次，缺失时由用户决定何时继续查询。
            self.opencode_unconfirmed = Some(pending);
            self.opencode_capabilities = None;
            self.check_original();
            return;
        }
        let Some(page) = projected_page(&data["messages"]) else {
            return self.keep_original(pending, "OPENCODE_REPLY_INVALID".into());
        };
        self.opencode_local_session = Some(pending.local_session_id);
        if pending.text.is_none() && data["proposalSchema"].as_str().is_some_and(crate::gameplay::resident_chat::previous)
            && page.first().is_some_and(|m|m.speaker==Speaker::User && crate::gameplay::resident_chat::requested(&m.text)){
            self.opencode_unconfirmed=None;
            self.opencode_notice=None;
            self.chat.set_phase(ChatPhase::Consult);
            self.recover_previous_play(original);
            return;
        }
        if data["proposalSchema"]==crate::gameplay::resident_chat::schema()
            || pending.text.as_deref().is_some_and(crate::gameplay::resident_chat::requested) {
            let [user,assistant]=page.as_slice() else {return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into())};
            if user.speaker!=Speaker::User || assistant.speaker!=Speaker::Assistant
                || !crate::gameplay::resident_chat::requested(&user.text)
                || data["proposalSchema"]!=crate::gameplay::resident_chat::schema() {
                return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into());
            }
            self.opencode_unconfirmed=None;
            self.opencode_notice=None;
            self.chat.set_phase(ChatPhase::Consult);
            // 冷启动只找回此前的制作候选，不把旧居民回答写到新开的一局。
            if pending.text.is_none() {
                self.recover_previous_play(original);
            } else if self.view.branch_id.as_deref()==data["sourceBranch"].as_str()
                && self.view.range_context.as_ref().is_some_and(|(h,_)|data["sourceSnapshot"]==h.as_str()) {
                self.receive_resident(original,&user.text,&assistant.text);
            }
            return
        }
        self.range_candidate = None;
        self.model_candidate = None;
        // 旧版任务摘要不匹配时不得落入普通聊天并显示原始模型对象。
        let play_schema = data["proposalSchema"].as_str()
            .and_then(crate::gameplay::blueprint::ReceiptSchema::identify);
        if page.first().is_some_and(|m|m.speaker==Speaker::User && crate::gameplay::blueprint::requested(&m.text))
            && play_schema.is_none() {
            self.opencode_unconfirmed=None;
            self.chat_messages=vec![page[0].clone()];
            self.chat.set_phase(ChatPhase::Consult);
            self.opencode_notice=Some(("PLAY_SCHEMA_CHANGED".into(),crate::adventure_copy::tr(self.map_copy.locale(),"stale").into()));
            return
        }
        if let Some(revision) = play_schema {
            let [user,assistant]=page.as_slice() else{return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into())};
            if user.speaker!=Speaker::User || assistant.speaker!=Speaker::Assistant
                || !crate::gameplay::blueprint::requested(&user.text) {
                return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into())
            }
            self.opencode_unconfirmed=None;
            self.opencode_notice=None;
            self.chat.set_phase(ChatPhase::Consult);
            self.chat_messages=vec![user.clone()];
            let reply = self.receive_play(original,&user.text,&assistant.text,
                revision,
                data["sourceBranch"].as_str(),data["sourceSnapshot"].as_str());
            match reply {
                Ok(text)=>self.chat_messages.push(ChatMessage{speaker:Speaker::Assistant,text}),
                Err(code)=>{
                    // 界面候选校验失败不代表项目版本变化。保留上一版可试玩候选，按原因提示修正。
                    let locale = self.map_copy.locale();
                    let reason = match code {
                        "PLAY_MENU_INVALID" => crate::gameplay::hud::copy::tr(locale, "badMenu"),
                        "PLAY_UI_LAYOUT" => crate::gameplay::hud::copy::tr(locale, "badLayout"),
                        "PLAY_UI_BINDING" => crate::gameplay::hud::copy::tr(locale, "binding"),
                        "PLAY_UI_CONTRAST" => crate::gameplay::hud::copy::tr(locale, "contrast"),
                        "PLAY_SPEC_INVALID" | "PLAY_UI_INVALID" => crate::adventure_copy::tr(locale, "invalid"),
                        _ => crate::adventure_copy::tr(locale, "stale"),
                    };
                    self.opencode_notice=Some((code.into(),reason.into()));
                    self.recover_previous_play(original);
                }
            }
            return
        }
        if data["proposalSchema"] == crate::motion_snapshot::recipe::schema_hash(){
            // 只接收已按原启动号对账的当前分支，旧回执不得自动写入新版本。
            let [user,assistant]=page.as_slice() else{return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into())};
            if user.speaker!=Speaker::User||assistant.speaker!=Speaker::Assistant||!crate::motion_snapshot::recipe::requested(&user.text){
                return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into())
            }
            self.opencode_unconfirmed=None;
            self.opencode_notice=None;
            self.chat.set_phase(ChatPhase::Consult);
            self.chat_messages=vec![user.clone()];
            let i=self.map_copy.locale();
            let parsed=crate::motion_snapshot::recipe::Recipe::parse(&assistant.text);
            if self.view.branch_id.as_deref()!=data["sourceBranch"].as_str()||
                !self.view.range_context.as_ref().is_some_and(|(h,_)|data["sourceSnapshot"]==h.as_str()){
                self.opencode_notice=Some(("RPG_SOURCE_CHANGED".into(),crate::adventure_copy::tr(i,"stale").into()));
            }else if let Ok(recipe)=parsed{
                self.chat_messages.push(ChatMessage{speaker:Speaker::Assistant,text:format!("{} · {} · {}",recipe.title,recipe.regions.join(" → "),crate::adventure_copy::tr(i,"review"))});
                self.open_adventure(Some((original,recipe)));
            }else{
                self.opencode_notice=Some(("RPG_RECIPE_INVALID".into(),crate::adventure_copy::tr(i,"invalid").into()));
            }
            return
        }
        if data["proposalSchema"] == crate::asset3d::schema_hash() {
            // 回读器已按原助手消息 ID 核过摘要。仅接受这个请求的一问一答及其专用任务类型。
            self.opencode_unconfirmed = None;
            self.opencode_notice = None;
            self.chat.set_phase(ChatPhase::Consult);
            let [user,assistant] = page.as_slice() else {return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into())};
            if user.speaker!=Speaker::User || assistant.speaker!=Speaker::Assistant
                || !crate::asset3d::requested(&user.text){
                return self.keep_original(pending,"OPENCODE_REPLY_INVALID".into())
            }
            let candidate=crate::asset3d::review::Candidate::new(original,&self.view,data,&assistant.text);
            self.chat_messages=vec![user.clone()];
            match candidate{
                Ok(mut c)=>{
                    if !c.submission.current(&self.view){ c.mark_sent();self.send(super::Action::CheckModel(c.submission.clone())); }
                    self.model_candidate=Some(c);
                    self.chat.set_phase(ChatPhase::Plan);
                }
                Err(e)=>self.opencode_notice=Some((e.into(),self.map_copy.t("chat.error.model").into())),
            }
            return
        }
        self.chat_messages = page;
        let ops = data["proposalSchema"] == crate::opencode_session::OPS_SCHEMA;
        let tuning=data["proposalSchema"]==crate::project_dialogue::production::tune_schema();
        let actor=data["proposalSchema"]==crate::project_dialogue::actor::schema();
        let playable=actor || tuning || data["proposalSchema"]==crate::project_dialogue::production::schema();
        if (playable || ops || data["proposalSchema"]
            == "sha256:a4d6111fb7c696fe4135f5562975da43ec935a9a5fcdfad1d1f99d42610144bd")
            && let Some(message) = self.chat_messages.last()
            && message.speaker == Speaker::Assistant
            && let Ok(proposal) = (if actor {
                // 只对本回合一问一答验明文件名；不允许角色协议冒充旧战斗方案。
                match self.chat_messages.as_slice() {
                    [user,_] if user.speaker==Speaker::User =>
                        crate::core_host::wire::parse(message.text.as_bytes(),4096)
                            .ok().filter(|p|crate::project_dialogue::actor::validate(p,&user.text))
                            .ok_or_else(||String::from("FPS_ACTOR_INVALID")),
                    _=>Err("FPS_ACTOR_INVALID".into())
                }
            }else if tuning {crate::opencode_session::android_fps::tune(&message.text)}else if playable {crate::opencode_session::android_fps::playable(&message.text)}else{crate::opencode_session::android_fps::validate(&message.text)})
            && ops == (proposal["goal"] == "defuse")
            && let (Some(snapshot), Some(branch)) = (
                data["sourceSnapshot"].as_str(),
                data["sourceBranch"].as_str(),
            )
        {
            self.range_candidate = Some(crate::range_adoption::Candidate {
                start: original,
                base: self.view.head.clone(),
                branch: branch.into(),
                snapshot: snapshot.into(),
                data: proposal,
            });
        }
        self.opencode_unconfirmed = None;
        self.opencode_notice = None;
        if playable && self.range_candidate.is_none(){
            // 无效交付物不得将原始协议文本显示成助手回复，原号仍可回查。
            self.chat_messages.truncate(1);
            self.opencode_notice=Some(("FPS_SCHEMA_INVALID".into(),self.map_copy.t("chat.error.model").into()));
        }
        self.chat.set_phase(
            if self
                .range_candidate
                .as_ref()
                .is_some_and(|c| c.current(&self.view))
            {
                ChatPhase::Plan
            } else {
                ChatPhase::Consult
            },
        );
    }
}

fn projected_page(value: &Value) -> Option<Vec<ChatMessage>> {
    let messages = value.as_array()?;
    if !(2..=100).contains(&messages.len()) {
        return None;
    }
    messages
        .iter()
        .map(|item| {
            let speaker = match item["speaker"].as_str()? {
                "user" => Speaker::User,
                "assistant" => Speaker::Assistant,
                _ => return None,
            };
            Some(ChatMessage {
                speaker,
                text: item["text"].as_str()?.to_owned(),
            })
        })
        .collect()
}

// 与聊天页沿用同一组语言顺序、按钮和标题。预览只解释已校验的数据，不执行模型文本。
impl Editor {
    fn range_summary(&self, c: &crate::range_adoption::Candidate) -> String {
        let p = &c.data;
        let i = self.map_copy.locale();
        if p["format"]=="fps-actor/1" {
            let mut text=crate::project_dialogue::actor::summary(p,i);
            if c.unchanged_actor(&self.view){
                text.push_str(&[" · Already set, no changes"," · 已是当前设置，无需修改"," · 已是目前設定，無需修改"," · 変更なし"," · 변경 사항 없음"," · Sin cambios"," · Aucun changement"][i]);
            }
            return text;
        }
        if c.tuning(){
            let label=|row:[&'static str;7]|row[i];
            let mut parts=vec![label(["Keep map","保留原地图","保留原地圖","マップ維持","지도 유지","Conservar mapa","Conserver la carte"])];
            if p["outfit"]!="keep"{parts.push(label(["Human","人类角色","人類角色","人間","사람","Humanos","Humains"]))}
            let mut flags=vec![];
            for(k,name)in [
                ("ak47","AK-47"),("squad",label(["Squad","战术协同","戰術協同","連携","협동","Escuadrón","Escouade"])),
                ("shotAudio",label(["Sound","枪声","槍聲","銃声","총성","Sonido","Son"])),
                ("playerGrenades",label(["Grenades","我方手雷","我方手雷","手榴弾","수류탄","Granadas","Grenades"])),
                ("enemyGrenades",label(["Enemy grenades","敌方手雷","敵方手雷","敵手榴弾","적 수류탄","Granadas enemigas","Grenades adverses"]))
            ]{flags.push(format!("{}{}",if p[k]==true{"✓"}else{"×"},name))}
            let guns=p["enemyWeapons"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" / ").to_uppercase();
            return format!("{}\n{}\n{}",parts.join(" · "),guns,flags.join("  "))
        }
        let cover = [
            "Cover",
            "掩体",
            "掩體",
            "遮蔽物",
            "엄폐물",
            "Coberturas",
            "Abris",
        ][i];
        let ops = p["goal"] == "defuse";
        let battle=p["combat"]["mode"]=="combat";
        let targets = if battle&&!ops {["Enemies","敌人","敵人","敵","적","Enemigos","Ennemis"][i]} else if ops { ["Raiders","匪徒","匪徒","襲撃者","공격자","Asaltantes","Assaillants"][i] } else { [
            "Targets",
            "靶位",
            "靶位",
            "標的",
            "표적",
            "Objetivos",
            "Cibles",
        ][i] };
        let hint = if c.present(&self.view) {
            [
                "Saved",
                "已保存",
                "已儲存",
                "保存済み",
                "저장됨",
                "Guardado",
                "Enregistré",
            ][i]
        } else if c.current(&self.view) && ops {
            ["Defend A / B · Defuse","防守 A / B · 拆弹","防守 A / B · 拆彈","A / B 防衛・解除","A / B 방어 · 해체","Defiende A / B · Desactiva","Défendre A / B · Désamorcer"][i]
        } else if c.current(&self.view)&&battle{
            ["Defeat all enemies","消灭全部敌人","消滅全部敵人","敵を全滅させる","적 모두 처치","Derrota a los enemigos","Éliminez tous les ennemis"][i]
        } else if c.current(&self.view) {
            [
                "Hit all targets",
                "击中全部靶位",
                "擊中全部靶位",
                "すべての標的に命中",
                "모든 표적 명중",
                "Acertar a todos los objetivos",
                "Toucher toutes les cibles",
            ][i]
        } else {
            [
                "A new blank 3D scene is required.",
                "请在新的空白 3D 场景中生成。",
                "請在新的空白 3D 場景中產生。",
                "新規の空の 3D シーンが必要です。",
                "새 빈 3D 씬이 필요합니다.",
                "Se requiere una nueva escena 3D vacía.",
                "Une nouvelle scène 3D vide est requise.",
            ][i]
        };
        format!(
            "{} · {} × {} m\n{}  {}     {}  {}\n{hint}",
            p["name"].as_str().unwrap_or_default(),
            p["arena"]["widthM"],
            p["arena"]["depthM"],
            cover,
            p["arena"]["cover"].as_array().map_or(0, Vec::len),
            targets,
            p["targets"].as_array().map_or(0, Vec::len)
        )
    }

    pub(in crate::window) fn model_stages(&mut self,ui:&mut eframe::egui::Ui)->Vec<super::chat_panel::Stage>{
        let Some(c)=self.model_candidate.as_mut() else{return vec![]};
        let saved=c.saved(&self.view);
        let detail=c.summary(self.map_copy.locale(),saved);
        let stage=super::chat_panel::Stage{title:c.submission.model.name().to_owned(),detail:format!("GLB · {} KiB",c.submission.model.glb.len().div_ceil(1024)),
            status:format!("r{}",self.view.head),tone:if saved{crate::design::Tone::Ok}else{crate::design::Tone::Info}};
        self.chat_messages.truncate(1);
        self.chat_messages.push(ChatMessage{speaker:Speaker::Assistant,text:detail});
        if c.show(ui,self.map_copy.locale(),crate::asset3d::review::title(self.map_copy.locale()),&self.view,self.busy){
            let submission=c.submission.clone();
            if c.checking(){
                self.send(super::Action::CheckModel(submission));
            }else{
                c.mark_sent();
                self.send(super::Action::AdoptModel(submission));
            }
        }
        vec![stage]
    }

    pub(in crate::window) fn range_stages(
        &mut self,
        ui: &mut eframe::egui::Ui,
    ) -> Vec<super::chat_panel::Stage> {
        use crate::design::{self, ButtonKind, Tone};
        use eframe::egui;
        let Some(c) = self.range_candidate.clone() else {
            return vec![];
        };
        let summary = self.range_summary(&c);
        if let Some(last) = self.chat_messages.last_mut() {
            last.text = summary.clone()
        }
        if !c.current(&self.view) {
            self.reviewing_range = false;
            self.chat.set_phase(ChatPhase::Consult);
            if c.present(&self.view) {
                return vec![super::chat_panel::Stage {
                    title: c.data["name"].as_str().unwrap_or_default().into(),
                    detail: crate::shell::text(self.map_copy, "shell.nav.scene").into(),
                    status: format!("r{}", self.view.head),
                    tone: Tone::Ok,
                }];
            }
            return vec![];
        }
        if self.reviewing_range && !self.busy {
            self.reviewing_range = false;
            if let Some(review) = self
                .view
                .range_review
                .as_ref()
                .filter(|r| r.candidate.start == c.start)
            {
                let i = self.map_copy.locale();
                let mut adopt = false;
                let modal = egui::Modal::new(egui::Id::new("range-review")).show(ui.ctx(), |ui| {
                    ui.set_width((ui.ctx().content_rect().width() - 64.).clamp(224., 420.));
                    design::panel_heading(ui, self.map_copy.t("chat.plan.review"));
                    ui.add_space(10.);
                    ui.label(egui::RichText::new(&summary).color(design::INK).size(14.));
                    ui.add_space(8.);
                    let added = [
                        "Objects",
                        "场景对象",
                        "場景物件",
                        "オブジェクト",
                        "오브젝트",
                        "Objetos",
                        "Objets",
                    ][i];
                    let rules = [
                        "Rules",
                        "规则文档",
                        "規則文件",
                        "ルール",
                        "규칙",
                        "Reglas",
                        "Règles",
                    ][i];
                    if c.tuning() {
                        ui.label(format!("r{}  ·  {}  {} → {}  ·  {}  1 → 1",c.base,added,review.count,review.count,rules));
                    }else{
                    ui.label(format!(
                        "r{}  ·  {}  0 → {}  ·  {}  +1",
                        c.base, added, review.count, rules
                    ));
                    // 俯视图以同一米制比例绘制，负 Z 朝上，便于在提交前核对掩体与出生点。
                    let p = &c.data;
                    let w = p["arena"]["widthM"].as_f64().unwrap() as f32;
                    let h = p["arena"]["depthM"].as_f64().unwrap() as f32;
                    let (box_rect, _) = ui.allocate_exact_size(
                        egui::vec2(
                            ui.available_width(),
                            (ui.ctx().content_rect().height() * 0.30).min(260.),
                        ),
                        egui::Sense::hover(),
                    );
                    let scale = ((box_rect.width() - 12.) / w).min((box_rect.height() - 12.) / h);
                    let at = |v: &Value| {
                        box_rect.center()
                            + egui::vec2(
                                v["xM"].as_f64().unwrap() as f32,
                                v["zM"].as_f64().unwrap() as f32,
                            ) * scale
                    };
                    let painter = ui.painter();
                    painter.rect_filled(
                        egui::Rect::from_center_size(box_rect.center(), egui::vec2(w, h) * scale),
                        4.,
                        egui::Color32::from_rgb(232, 239, 249),
                    );
                    for v in p["arena"]["cover"].as_array().unwrap() {
                        painter.rect_filled(
                            egui::Rect::from_center_size(
                                at(v),
                                egui::vec2(
                                    v["widthM"].as_f64().unwrap() as f32,
                                    v["depthM"].as_f64().unwrap() as f32,
                                ) * scale,
                            ),
                            1.,
                            design::MUTED,
                        );
                    }
                    // 只投影已校验的模型坐标，复核和试玩共用 A/B 顺序。
                    if let Some(sites)=p["objective"]["sites"].as_array(){
                        for (j,site) in sites.iter().enumerate() {
                            let mark=box_rect.center()+egui::vec2(site[0].as_f64().unwrap() as f32,
                                site[1].as_f64().unwrap() as f32)*scale;
                            painter.circle_filled(mark,8.,egui::Color32::from_rgb(21,79,173));
                            painter.text(mark,egui::Align2::CENTER_CENTER,["A","B"][j],
                                egui::FontId::proportional(12.),egui::Color32::WHITE);
                        }
                    }
                    for v in p["targets"].as_array().unwrap() {
                        painter.circle_filled(
                            at(v),
                            (scale * v["halfExtentM"].as_f64().unwrap() as f32).max(3.),
                            design::RED,
                        );
                    }
                    painter.circle_filled(
                        at(&p["spawn"]),
                        4.,
                        egui::Color32::from_rgb(35, 91, 210),
                    );
                    }
                    ui.add_space(12.);
                    ui.horizontal_wrapped(|ui| {
                        let cancel = [
                            "Cancel",
                            "取消",
                            "取消",
                            "キャンセル",
                            "취소",
                            "Cancelar",
                            "Annuler",
                        ][i];
                        let apply = [
                            "Apply to scene",
                            "采用到场景",
                            "套用到場景",
                            "シーンに適用",
                            "씬에 적용",
                            "Aplicar a la escena",
                            "Appliquer à la scène",
                        ][i];
                        if ui
                            .add(
                                design::button(cancel, None, ButtonKind::Default)
                                    .min_size(egui::vec2(0., 44.)),
                            )
                            .clicked()
                        {
                            ui.close()
                        }
                        if ui
                            .add(
                                design::button(apply, None, ButtonKind::Primary)
                                    .min_size(egui::vec2(0., 44.)),
                            )
                            .clicked()
                        {
                            adopt = true;
                            ui.close()
                        }
                    });
                });
                self.reviewing_range = !modal.should_close() && !adopt;
                if adopt {
                    self.send(super::Action::AdoptRange(c.start))
                }
            }
        }
        vec![super::chat_panel::Stage {
            title: c.data["name"].as_str().unwrap_or_default().into(),
            detail: self.map_copy.t("chat.plan.review").into(),
            status: format!("r{}", c.base),
            tone: Tone::Info,
        }]
    }
}
