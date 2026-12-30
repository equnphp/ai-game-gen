//! 固定关卡是游戏壳和编辑器唯一的数据接口。禁止打入项目数据库、路径、模型配置或聊天。
use super::*;
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Package {
    format: String,
    snapshot: String,
    scene: Value,
    rules: Value,
    locale: usize,
    mode: String,
}
impl Package {
    fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 1_048_576 {
            return Err(INVALID.into());
        }
        let p: Self = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        let s = &p.scene;
        if p.format != "gg-fps-player/1"
            || !matches!(p.mode.as_str(), "combat" | "range")
            || p.locale >= 7
            || p.snapshot.len() != 71
            || !p.snapshot.starts_with("sha256:")
            || !p.snapshot[7..].bytes().all(|c| c.is_ascii_hexdigit())
            || s["kind"] != "scene3d"
            || s["schemaVersion"] != 1
            || s["documentId"].as_str().is_none()
            || s["documentId"] != p.rules["sceneDocumentId"]
            || p.rules["goal"] != "hit_all_targets"
            || s["body"]["format"] != "gg-scene3d/1"
            || s["body"]["objects"].as_array().is_none_or(|v| v.len() > 64)
            || !p.rules["yawCdeg"]
                .as_i64()
                .is_some_and(|v| (-36000..=36000).contains(&v))
        {
            return Err(INVALID.into());
        }
        Ok(p)
    }
}
// 独立游戏壳与导出校验只接收五个规则字段；对话给出的战斗参数属于编辑器试玩配置。
fn standalone_rules(rules: &Value) -> Value {
    let mut out = rules.clone();
    if let Some(fields) = out.as_object_mut() {
        fields.remove("combat");
    }
    out
}
fn export(level: &Level, combat: bool, locale: usize) -> Result<String, String> {
    // 导出入口也独立检查正式快照。草稿摘要和独立播放器均无发包权限。
    if level.source!=super::Source::Committed || level.consumer.is_empty() {return Err(INVALID.into())}
    let payload = Package {
        format: "gg-fps-player/1".into(),
        snapshot: level.snapshot.clone(),
        scene: level.scene.clone(),
        rules: standalone_rules(&level.rules),
        locale,
        mode: if combat { "combat" } else { "range" }.into(),
    };
    let bytes = serde_json::to_vec(&payload).map_err(|_| INVALID)?;
    Package::decode(&bytes)?;
    let slot = crate::android_entry::fps_slot()?;
    let temp = slot.join("level.pending");
    // 排他写入，签名服务只读同目录中原子公布的最终文件。
    if !matches!(crate::android_entry::fps_export("poll").as_str(), "busy") {
        if temp.is_file() && !temp.is_symlink() {
            std::fs::remove_file(&temp).map_err(|_| "FPS_EXPORT_WRITE")?;
        }
    } else {
        return Err("FPS_EXPORT_BUSY".into());
    }
    let result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp);
        let mut f = file?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&temp, slot.join("level.json"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("FPS_EXPORT_WRITE".into());
    }
    Ok(crate::android_entry::fps_export("build"))
}
#[derive(Default)]
pub(in crate::viewport) struct Export {
    status: String,
}
impl Export {
    pub(in crate::viewport) fn active(&self) -> bool {
        !self.status.is_empty()
    }
    pub(in crate::viewport) fn confirm(&mut self) {
        self.status = "confirm".into();
    }
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        level: &Level,
        combat: bool,
        i: usize,
    ) -> Result<bool, String> {
        // 旧独立壳会剥离战斗参数，不能让玩家把缺失角色的包当作本次试玩的成品。
        if self.status=="confirm" && level.actor.is_some() {
            self.status="actor_preview_only".into();
        }
        self.show_named(ui, level.scene["body"]["name"].as_str().unwrap_or(""), i, false, || export(level,combat,i))
    }
    // 签名确认和系统另存操作复用同一套交互，应用身份、装配和私有槽由各档独立约束。
    pub(in crate::viewport) fn show_named(
        &mut self, ui:&mut egui::Ui, title:&str, i:usize, world:bool,
        build:impl FnOnce()->Result<String,String>,
    )->Result<bool,String>{
        if self.status.is_empty() {
            return Ok(false);
        }
        if self.status == "busy" {
            self.status = crate::android_entry::fps_export(if world {"worldPoll"}else{"poll"});
        }
        let center = ui.max_rect().center();
        ui.painter()
            .rect_filled(ui.max_rect(), 0., Color32::from_rgb(17, 35, 54));
        let msg = match self.status.as_str() {
            "actor_preview_only" => [
                "Custom characters are available in preview only",
                "自定义角色目前仅支持编辑器试玩，暂不能导出",
                "自訂角色目前僅支援編輯器試玩，暫不能匯出",
                "カスタムキャラはプレビュー専用です",
                "맞춤 캐릭터는 미리 보기에서만 지원됩니다",
                "Personajes propios solo en vista previa",
                "Personnages personnalisés en aperçu uniquement",
            ][i],
            "busy" => [
                "Signing APK…",
                "正在签名…",
                "正在簽名…",
                "署名中…",
                "서명 중…",
                "Firmando…",
                "Signature…",
            ][i],
            "saved" => [
                "APK saved",
                "APK 已保存",
                "APK 已儲存",
                "保存しました",
                "저장됨",
                "APK guardado",
                "APK enregistré",
            ][i],
            "error:SAF_CANCELLED" => [
                "Save cancelled",
                "已取消另存",
                "已取消另存",
                "保存中止",
                "저장 취소",
                "Cancelado",
                "Annulé",
            ][i],
            "done" => [
                "APK signed",
                "APK 已签名",
                "APK 已簽名",
                "署名完了",
                "서명됨",
                "APK firmado",
                "APK signé",
            ][i],
            "confirm" => [
                "Sign with this device’s development key (create if needed)",
                "使用本机开发密钥签名（没有时创建）",
                "使用本機開發金鑰簽名（若無則建立）",
                "端末の開発鍵で署名（なければ作成）",
                "기기 개발 키로 서명 (없으면 생성)",
                "Firmar con clave local (crear si falta)",
                "Signer avec la clé locale (créée si absente)",
            ][i],
            other => other,
        };
        ui.painter().text(
            center - Vec2::new(0., 68.),
            Align2::CENTER_CENTER,
            format!("{title}   ·   APK"),
            FontId::proportional(21.),
            Color32::WHITE,
        );
        ui.painter().text(
            center - Vec2::new(0., 18.),
            Align2::CENTER_CENTER,
            msg,
            FontId::proportional(14.),
            Color32::WHITE,
        );
        let button = |ui: &mut egui::Ui, dx: f32, s: &str| {
            ui.put(
                Rect::from_center_size(center + Vec2::new(dx, 46.), Vec2::new(158., 46.)),
                egui::Button::new(s),
            )
            .clicked()
        };
        if self.status != "busy" {
            let old = self.status.clone();
            if button(
                ui,
                -88.,
                ["Back", "返回", "返回", "戻る", "뒤로", "Volver", "Retour"][i],
            ) {
                self.status.clear();
            }
            if old == "confirm"
                && button(
                    ui,
                    88.,
                    [
                        "Sign APK",
                        "签名导出",
                        "簽名匯出",
                        "署名",
                        "서명",
                        "Firmar",
                        "Signer",
                    ][i],
                )
            {
                self.status = build().unwrap_or_else(|e| e);
            }
            if matches!(old.as_str(), "done" | "error:SAF_CANCELLED" | "saved")
                && button(
                    ui,
                    88.,
                    [
                        "Save as…",
                        "另存为…",
                        "另存為…",
                        "保存",
                        "저장",
                        "Guardar",
                        "Enregistrer",
                    ][i],
                )
            {
                self.status = crate::android_entry::fps_export(if world {"worldSave"}else{"save"});
            }
        }
        Ok(true)
    }
}
struct Game {
    player: Player,
    viewport: Viewport,
    render: Option<RenderState>,
    locale: usize,
}
impl eframe::App for Game {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if self.player.active()
            && self
                .player
                .show(ui, self.render.as_ref(), &mut self.viewport, self.locale)
                .is_err()
        {
            let _ = crate::android_entry::preview_orientation(false);
        }
    }
}
pub(crate) fn standalone(bytes: Vec<u8>, options: eframe::NativeOptions) -> Result<(), String> {
    let p = Package::decode(&bytes)?;
    let locale = p.locale;
    let level = Level {
        source: super::Source::Standalone,
        actor:None,
        consumer: String::new(),
        snapshot: p.snapshot,
        scene: p.scene,
        rules: p.rules,
    };
    let player = Player {
        level: Some(level),
        combat: p.mode == "combat",
        game_only: true,
        waiting: Some(Instant::now()),
        ..Default::default()
    };
    eframe::run_native(
        "Game",
        options,
        Box::new(move |cc| {
            crate::android_fonts::apply(&cc.egui_ctx, locale);
            Ok(Box::new(Game {
                player,
                viewport: Viewport::new(),
                render: cc.wgpu_render_state.clone(),
                locale,
            }))
        }),
    )
    .map_err(|e| e.to_string())
}
