//! 从当前主对话明确选择本机模板。只保存类型化初始候选，与模型回合、试玩进度、采用簿分开。
use super::*;
use crate::gameplay::{
    View,
    blueprint::Spec,
    genre,
    hud::{
        Field, UiProgram,
        copy::tr,
        pages::{
            Action, Artwork, Effect, Entrance, Fit, Kind, Listing, Page, Skin, Source, Style,
            Widget,
        },
    },
    hud_menu::{Button, Item, Menu, Target},
};
use crate::project_dialogue::pair::{Intent, Template};

pub(super) fn local_label(i: usize) -> &'static str {
    [
        "Local template",
        "本地模板",
        "本機範本",
        "端末内のテンプレート",
        "로컬 템플릿",
        "Plantilla local",
        "Modèle local",
    ]
    .get(i)
    .copied()
    .unwrap_or("Local template")
}

fn intro(i: usize) -> &'static str {
    [
        "Creates a project with an editable preview. No model call. Play before applying.",
        "在本机创建项目和可编辑的试玩候选，不调用模型。试玩后可决定是否采用。",
        "在本機建立專案和可編輯的試玩候選，不呼叫模型。試玩後可決定是否採用。",
        "モデルを使わずに端末内でプロジェクトを作成します。試遊してから採用できます。",
        "모델 호출 없이 이 기기에 프로젝트를 만듭니다. 플레이 후 적용할 수 있습니다.",
        "Crea un proyecto editable sin usar el modelo. Pruébalo antes de aplicarlo.",
        "Crée un projet modifiable sans modèle. Essayez-le avant de l’adopter.",
    ][i]
}

// 沿用作品 UI 定义和商店账本。页面、控件、标题、样式、库存和事件均可进入同一工作流编辑。
fn interface(spec: &Spec, i: usize) -> UiProgram {
    let (meter, secondary) = match spec.genre {
        2 => (Field::Stamina, Field::Status),
        5 => (Field::Pickups, Field::Failures),
        6 | 7 | 9 | 10 | 11 => (Field::Health, Field::Status),
        19 => (Field::Gates, Field::Rank),
        3 => (Field::Chapter, Field::Speed),
        4 | 15 => (Field::Chapter, Field::Failures),
        _ => (Field::Chapter, Field::Status),
    };
    let word = |k| tr(i, k).to_string();
    let mut menu = Menu {
        coins: 60,
        ..Menu::default()
    };
    for action in [Target::Bag, Target::Shop] {
        menu.buttons.push(Button {
            label: word(action.key()),
            action,
            body: String::new(),
        });
    }
    for (idx, price) in [10, 20, 35].into_iter().enumerate() {
        menu.items.push(Item {
            id: idx as u16 + 1,
            name: format!("{} {}", word("material"), idx + 1),
            price,
            stock: 3,
        });
    }
    let tile = |id: &str, kind, rect| Widget {
        id: id.into(),
        kind,
        rect,
        style: Style::default(),
        text: String::new(),
        action: None,
        field: None,
        image: None,
        list: None,
    };
    let page = Page {
        id: "status".into(),
        title: word("fields"),
        background: None,
        overlay: false,
        transition: Some(Entrance {
            effect: Effect::Slide,
            ms: 220,
        }),
        widgets: vec![
            Widget {
                image: Some(Skin {
                    art: Artwork::Badge,
                    fit: Fit::Contain,
                    border: None,
                }),
                ..tile("icon", Kind::Image, [20, 18, 160, 142])
            },
            Widget {
                text: spec.title.clone(),
                style: Style {
                    size: Some(20),
                    ..Default::default()
                },
                ..tile("heading", Kind::Text, [195, 18, 785, 142])
            },
            Widget {
                field: Some(meter),
                ..tile("progress", Kind::Gauge, [20, 185, 960, 175])
            },
            Widget {
                list: Some(Listing {
                    source: Source::Fields,
                    columns: 1,
                    choices: vec![],
                }),
                ..tile("data", Kind::List, [20, 390, 960, 380])
            },
            Widget {
                action: Some(Action::Resume),
                text: word("continue"),
                ..tile("play", Kind::Button, [20, 810, 960, 155])
            },
        ],
    };
    let mut layout = crate::gameplay::hud_tiles::Layout::default();
    let mut progress = crate::gameplay::hud_tiles::Tile::plain(meter);
    progress.meter = true;
    layout.put(progress);
    UiProgram {
        layout,
        title: spec.title.clone(),
        // 初始状态页、游戏内浮层和可视化编辑共用同一组绑定；旧作品不套用新模板。
        fields: match spec.genre {
            19 => vec![meter, secondary, Field::Laps, Field::Speed],
            7 | 10 | 11 => vec![meter, Field::Allies, Field::Hostiles, Field::ReadyIn],
            6 | 9 => vec![meter, Field::Hostiles, Field::ReadyIn, Field::Status],
            _ => vec![meter, secondary, Field::Steps, Field::Title],
        },
        menu,
        pages: vec![page],
        ..Default::default()
    }
}

pub(super) fn build(
    id: Uuid,
    name: &str,
    genre: u8,
    mode: AuthoringMode,
    lang: usize,
) -> Option<Box<Template>> {
    if !(1..=19).contains(&genre) || lang >= 7 {
        return None;
    }
    let origin = Uuid::new_v4();
    let mut spec = Spec {
        title: name
            .chars()
            .filter(|c| c.is_alphanumeric() || " -·".contains(*c))
            .take(24)
            .collect::<String>()
            .trim()
            .into(),
        genre,
        difficulty: 1,
        length: 3,
        seed: origin.as_u128() as u16,
        view: match mode {
            AuthoringMode::Flat => View::Top,
            AuthoringMode::Isometric => View::Isometric,
            AuthoringMode::ThreeDimensional => View::Spatial,
        },
        chapters: vec![],
        parameters: Default::default(),
    };
    if !spec.title.chars().any(char::is_alphanumeric) {
        spec.title = genre::label(genre, lang)
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(24)
            .collect();
    }
    spec.view = spec.effective_view();
    // 每种初始读数都必须有真实的关卡数据，并且从第一次试玩起就有可达的目标。
    if genre == 11 {
        // 新建队伍冒险提供三人战术编队，已有项目仍读取自身设置。
        spec.parameters.squad = Some(3);
    }
    if genre == 5 {
        spec.parameters.pickups = Some(2);
        spec.parameters.checkpoint = Some(1);
    }
    if genre == 4 {
        spec.parameters.guard_count = Some(2);
    }
    let template = Box::new(Template {
        project: id,
        branch: None,
        intent: Intent {
            origin,
            request: Uuid::new_v4(),
            settings: Uuid::new_v4(),
            scene: Uuid::new_v4(),
            mode: mode.key().into(),
        },
        ui: interface(&spec, lang),
        spec,
    });
    if !template.validate(id) {
        return None;
    }
    template
        .spec
        .game(id, origin)
        .ok()?
        .start(Uuid::new_v4())
        .ok()?;
    Some(template)
}

impl Editor {
    pub(super) fn start_local_template(&mut self, id: Uuid) {
        let Some(item) = self.pair_item(id).filter(|item| {
            item.shell
                && item.pair.pending.is_none()
                && item.pair.intent.is_none()
                && item.pair.last_id.is_none()
        }) else {
            return;
        };
        let Some(genre) = self.phone.template_genre else {
            return;
        };
        if !self.phone_can_create(self.phone.mode) {
            return;
        }
        if let Some(template) = build(
            id,
            &item.name,
            genre,
            self.phone.mode,
            self.map_copy.locale(),
        ) {
            self.phone.queue(id, Change::StartTemplate(template));
        } else {
            self.phone.start_error = true;
        }
    }

    pub(super) fn template_sheet(&mut self, ui: &mut Ui) {
        let c = self.map_copy;
        let i = c.locale();
        let can_start = self.available
            && !self.busy
            && !self.phone.creating_local
            && self.phone.edited.is_none()
            && self.phone.storage.as_ref().is_some_and(Client::idle);
        timeline::paragraph(ui, intro(i), 14., MUTED);
        if let Some(g) = self.phone.template_genre {
            timeline::text_row(ui, genre::label(g, i), 16., true);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::hover());
            let w = (r.width() - 16.) / 3.;
            for m in AuthoringMode::ALL {
                let name = ["2D", "2.5D", "3D"][m.index()];
                if button(
                    ui,
                    rect(r.left() + m.index() as f32 * (w + 8.), r.top(), w, 46.),
                    name,
                    name,
                    self.phone.mode == m,
                    self.phone_can_create(m),
                ) {
                    self.phone.mode = m;
                }
            }
            if timeline::button_row(
                ui,
                "build-local",
                t(c, 61),
                true,
                can_start && self.phone_can_create(self.phone.mode),
            ) {
                if let Some(id) = self.phone.local_project {
                    self.start_local_template(id);
                } else if self.phone.composing {
                    if self.phone.first.trim().is_empty() {
                        self.phone.first = genre::label(g, i).into();
                    }
                    self.phone.creating_template = true;
                    self.phone.creating_local = true;
                    self.phone.start_error = false;
                    self.phone.first_changed = true;
                }
                ui.ctx().request_repaint();
                ui.close();
            }
            if timeline::button_row(ui, "pick-again", tr(i, "back"), false, true) {
                self.phone.template_genre = None;
            }
        } else {
            for g in 1..=19 {
                if timeline::button_row(
                    ui,
                    &format!("local-{g}"),
                    genre::label(g, i),
                    false,
                    can_start,
                ) {
                    self.phone.template_genre = Some(g);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_templates_are_editable_and_playable_in_all_spaces_and_languages() {
        for i in 0..7 {
            for mode in AuthoringMode::ALL {
                for g in 1..=19 {
                    let project = Uuid::new_v4();
                    let t = build(project, genre::label(g, i), g, mode, i)
                        .unwrap_or_else(|| panic!("无法创建 {i} {mode:?} {g}"));
                    let copy: Template =
                        serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
                    assert!(copy.validate(project));
                    assert_eq!(copy.ui, t.ui);
                    assert_eq!(copy.spec, t.spec);
                    assert!(copy.branch.is_none());
                    assert!(!copy.validate(Uuid::new_v4()));
                    assert_eq!(copy.ui.menu.buttons.len(), 2);
                    if matches!(g, 6 | 7 | 9 | 10 | 11 | 19) {
                        let run = copy.spec.game(project, Uuid::new_v4()).unwrap().start(Uuid::new_v4()).unwrap();
                        for field in &copy.ui.fields {
                            assert!(field.read(&run, &copy.spec, 0, i).is_some());
                        }
                        if g == 11 {
                            assert_eq!(Field::Allies.value(&run, 0), Some(2));
                        }
                        if g == 19 {
                            assert_eq!(Field::Rank.value(&run, 0), Some(1));
                            assert_eq!(Field::Gates.value(&run, 0), Some(0));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_identity_or_space_cannot_be_used_to_bind_the_project() {
        let id = Uuid::new_v4();
        let mut t = build(id, "◆", 5, AuthoringMode::Flat, 1).unwrap();
        assert_eq!(t.spec.view, View::Side);
        assert_eq!(t.spec.parameters.pickups, Some(2));
        t.intent.mode = "3d".into();
        assert!(!t.validate(id));
        t.intent.mode = "2d".into();
        t.intent.origin = t.intent.scene;
        assert!(!t.validate(id));
        assert!(build(id, "X", 20, AuthoringMode::Flat, 1).is_none());
    }
}
