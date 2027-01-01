//! UI 回执只含界面差异，不能借机修改关卡或伪造进度。原案来自已确认消息。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    append::{MARK, PRIOR},
};
use crate::gameplay::hud::{Dock, Field, UiProgram, pages::Page};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Design,
    Menu,
    Canvas,
    Layout,
    Conditions,
    Remove,
}
pub(crate) fn mode(text: &str) -> Option<Mode> {
    let (cmd, body) = text.split_once(['：', ':'])?;
    if body.trim().is_empty() {
        return None;
    }
    match cmd.trim().to_ascii_lowercase().as_str() {
        "设计游戏ui" | "修改游戏ui" | "生成游戏ui" | "设计游戏界面" | "修改游戏界面"
        | "生成游戏界面" => Some(Mode::Design),
        "设置自由布局" | "自由布局" | "移动界面组件" => Some(Mode::Canvas),
        "设置游戏菜单" | "设计游戏菜单" | "修改游戏菜单" | "设置商店" | "设置游戏弹窗" => {
            Some(Mode::Menu)
        }
        "设置界面布局" | "调整界面布局" | "调整游戏布局" | "设置游戏布局" | "设置hud布局" => {
            Some(Mode::Layout)
        }
        "设置界面规则" | "设置游戏提示" | "设置界面提示" => {
            Some(Mode::Conditions)
        }
        "移除游戏ui" | "移除游戏界面" => Some(Mode::Remove),
        _ => None,
    }
}
pub(crate) fn instructions(m: Mode) -> &'static str {
    match m {
        Mode::Canvas => {
            r#"只输出一行位置JSON。示例{"pins":[{"field":"title","pos":[0,0,470]},{"field":"status","pos":[1000,0,470]},{"field":"pickups","pos":[1000,1000,470]}]}。仅改指定读数，field限当前fields。关名title，状态status，收集数pickups。pos是三个整数[横向,纵向,宽度]，左/中/右和上/中/下分别为0/500/1000。右对齐总是1000，不要减宽度。宽度200至1000，47%写470。避免在270点画布上重叠，行高44。首次未提及读数按fields顺序分两列。仅取消自由布局回{"pins":[]}"#
        }
        Mode::Menu => {
            r#"仅输出一行紧凑JSON，设置游戏主菜单和暂停菜单的附加按钮。例{"buttons":[{"label":"介绍","action":"popup","body":"介绍文字"},{"label":"背包","action":"bag"},{"label":"商店","action":"shop"}],"coins":100,"items":[{"id":1,"name":"补给","price":10,"stock":5}]}。buttons按显示顺序完整替换，最多8个，label不重复不超过16字。action仅popup、bag、shop、help、settings，除popup外不重复。只有popup必带body，1到128字。商店须同时提供背包、非空商品和初始金币0到99999。最多12种商品，id和price为1到65535整数、stock为1到99整数、name不超过20字。省略字段保持原样。只用游戏币。开始和返回按钮已内置，不输出其他属性。"#
        }
        Mode::Design => {
            r##"你是游戏内界面设计器。仅回一行紧凑JSON，不要代码块。根据用户意图和作品风格设计可玩界面。可用字段示例{"title":"星港","intro":"点亮信标，找到归途","start":"启航","win":"抵达","lose":"再试一次","surface":"#102638","ink":"#FFFFFF","accent":"#F8CE54","size":15,"corner":10,"columns":2,"dock":"top","motion":true,"fields":["chapter","status"]}。修改已有界面只回变化字段，不要回复原案。文字长度上限依次28、88、12、30、30字。surface是底色，ink和accent均需与底色高对比，建议深底浅字。字号12至22，圆角0至20，列数1至3，dock为top或bottom。fields为1至6个不同读数，可用chapter、title、genre、status（实时玩法数据）、steps。仅所有关都适用时可用平台跳跃failures和pickups、战场health、赛车speed和laps、攀爬stamina。自定义页面示例{"pages":[{"id":"bag","title":"行囊","widgets":[{"id":"close","kind":"button","text":"返回","rect":[800,880,180,100],"action":"resume"}]}]}。pages最多8页，每页最多32控件；控件id小写字母数字_-，rect是[x,y,宽,高]千分比且不越界；kind为text/button/bar/panel；bar须绑定已有field；button须有action；action仅{"openPage":"页面id"}、close、resume、menu、help、settings、popup、bag、shop，openPage目标必须存在。禁改玩法、操作、工程或增加字段。"##
        }
        Mode::Layout => {
            r#"只修改已有游戏HUD的排版。只返回一行紧凑JSON，只回变化项，不能改数据绑定、颜色、提示、关卡或玩法。例{"gap":6,"landscapeColumns":3,"tiles":[{"field":"chapter","dock":"top","meter":true},{"field":"status","dock":"bottom","wide":true,"center":true}]}。gap间距0到12，landscapeColumns横屏列数1到3或0跟随通用列数。tiles为局部修改数组，仅用现有ui.definition.fields中的英文id，标题title、状态status、收集数pickups、关卡号chapter。每项必须给field且不重复，dock可为top顶部、bottom底部、inherit随全局，wide独占整行，center居中，meter在文字下画实时进度条（仅chapter、pickups、stamina、health玩家合计生命）。未要求的属性省略。明确要求重排时才给order数组，完整排列所有原有fields。恢复默认排版只回{"reset":true}。不得复制示例中未要求的更改。"#
        }
        Mode::Conditions => {
            r#"只为已有游戏界面设置条件提示。仅回一行JSON，例{"rules":[{"id":"a","field":"chapter","op":"eq","value":1,"text":"出发"},{"id":"b","field":"pickups","op":"ge","value":1,"requires":"a","text":"已收集"}]}。这是完整替换，空数组表示明确清空，最多8项。id为1至16位唯一英文数字下划线。field为chapter(从1起的关号)或steps(操作数)，所有关适用时还可用平台failures或pickups、战场health、赛车speed或laps、攀爬stamina。op为eq相等/ge至少/le至多；value为非负整数，text为1至24字，requires可省略，只能引用前面一项的id。多项满足时显示最后一条。仅界面显示，不能操作游戏。"#
        }
        Mode::Remove => r#"只恢复原生界面，返回{"remove":true}。不要修改玩法或进度。"#,
    }
}
pub(crate) fn schema(m: Mode) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-ui-delta/1\n{}", instructions(m)))
    )
}
pub(super) fn identify(hash: &str) -> Option<Mode> {
    // 旧版只少了方位示例，位置数据合同未变。仅回读这份已知摘要，仍严格校验原始请求。
    if hash == "sha256:152cdbc26cf10955b4195ea1285cce7c139378dbaea8fff180841104204a8a2c" {
        return Some(Mode::Canvas);
    }
    [
        Mode::Design,
        Mode::Remove,
        Mode::Conditions,
        Mode::Layout,
        Mode::Menu,
        Mode::Canvas,
    ]
    .into_iter()
    .find(|m| hash == schema(*m))
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Draft {
    pub revision: u64,
    pub joint: bool,
    pub definition: Option<UiProgram>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Context {
    pub(super) spec: Spec,
    pub(super) ui: Draft,
}
pub(crate) fn bind(text: &str, spec: &Spec, ui: Draft, version: u64) -> String {
    let raw = serde_json::to_string(&Context {
        spec: spec.clone(),
        ui,
    })
    .expect("UI context");
    format!("{text}{PRIOR}{raw}{MARK}{version}")
}
pub(super) fn bound_context(text: &str) -> Result<(&str, Context)> {
    let (body, v) = text.rsplit_once(MARK).ok_or(BAD)?;
    let (request, raw) = body.rsplit_once(PRIOR).ok_or(BAD)?;
    let n = v.parse::<u64>().map_err(|_| BAD)?;
    if n.to_string() != v {
        return Err(BAD);
    }
    let ctx: Context = serde_json::from_str(raw).map_err(|_| BAD)?;
    ctx.spec.validate()?;
    if let Some(u) = &ctx.ui.definition {
        u.check(&ctx.spec)?
    }
    if (!ctx.ui.joint && n == 0)
        || (ctx.ui.joint && ctx.ui.revision != 0)
        || serde_json::to_string(&ctx).map_err(|_| BAD)? != raw
    {
        return Err(BAD);
    }
    Ok((request, ctx))
}
fn base(text: &str, m: Mode) -> Result<Context> {
    let (request, ctx) = bound_context(text)?;
    if mode(request) != Some(m)
        || (!matches!(m, Mode::Design | Mode::Menu) && ctx.ui.definition.is_none())
    {
        return Err(BAD);
    }
    Ok(ctx)
}
pub(crate) fn check(text: &str) -> bool {
    mode(text).is_none_or(|m| base(text, m).is_ok())
}
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
macro_rules! patch {
 ($($k:ident:$t:ty),+)=>{
 #[derive(Deserialize)]
 #[serde(deny_unknown_fields)]
 struct Patch{$(#[serde(default,deserialize_with="present")]$k:Option<$t>),+}
 impl Patch {fn apply(self,mut target:UiProgram)->Result<UiProgram>{
 if true $(&&self.$k.is_none())+{return Err(BAD)}
 $(if let Some(v)=self.$k{target.$k=v;})+
 Ok(target)}}
 }}
patch!(title:String,intro:String,start:String,win:String,lose:String,surface:String,ink:String,accent:String,
 size:u8,corner:u8,dock:Dock,columns:u8,fields:Vec<Field>,motion:bool,pages:Vec<Page>);
pub(crate) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<(Spec, Draft)> {
    let ReceiptSchema::Ui(m) = revision else {
        return Err(BAD);
    };
    let Context { spec, mut ui } = base(text, m)?;
    let raw = answer.trim();
    let raw = raw
        .strip_prefix("```json")
        .or_else(|| raw.strip_prefix("```"))
        .and_then(|v| v.strip_suffix("```"))
        .unwrap_or(raw)
        .trim();
    if !raw.starts_with('{') || raw.len() > 2048 {
        return Err(BAD);
    }
    let next = match m {
        Mode::Canvas => {
            let mut def = ui.definition.clone().ok_or(BAD)?;
            def.layout.patch_pins(&def.fields, raw)?;
            def.check(&spec)?;
            Some(def)
        }
        Mode::Menu => {
            let mut def = ui.definition.clone().unwrap_or_default();
            def.menu = def.menu.apply(raw)?;
            def.check(&spec)?;
            Some(def)
        }
        Mode::Layout => {
            let def = crate::gameplay::hud_tiles::modify(ui.definition.as_ref().ok_or(BAD)?, raw)?;
            def.check(&spec)?;
            Some(def)
        }
        Mode::Conditions => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Rules {
                rules: Vec<crate::gameplay::hud::conditions::Rule>,
            }
            let mut u = ui.definition.clone().ok_or(BAD)?;
            u.rules = serde_json::from_str::<Rules>(raw).map_err(|_| BAD)?.rules;
            u.check(&spec)?;
            Some(u)
        }
        Mode::Remove => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Removal {
                remove: bool,
            }
            if !serde_json::from_str::<Removal>(raw)
                .map_err(|_| BAD)?
                .remove
            {
                return Err(BAD);
            }
            None
        }
        Mode::Design => {
            let change: Patch = serde_json::from_str(raw).map_err(|_| BAD)?;
            let mut def = change.apply(ui.definition.clone().unwrap_or_default())?;
            // 读数重排保留局部布局，已删字段不能留在布局里或在以后添加时复活。
            def.layout.tiles.retain(|t| def.fields.contains(&t.field));
            if !def.layout.valid_pins(&def.fields) {
                def.layout.pins.clear()
            }
            def.check(&spec)?;
            Some(def)
        }
    };
    if ui.definition == next {
        return Err(BAD);
    }
    ui.definition = next;
    Ok((spec, ui))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::View;
    use uuid::Uuid;
    fn program(g: u8, view: View) -> Spec {
        Spec {
            title: "潮汐驿站".into(),
            parameters: Default::default(),
            chapters: vec![],
            genre: g,
            view,
            difficulty: 1,
            length: 2,
            seed: 7,
        }
    }
    #[test]
    fn conditional_patch_keeps_all_original_game_and_menu_fields() {
        let spec = program(5, View::Side);
        let ctx = Draft {
            revision: 0,
            joint: true,
            definition: Some(UiProgram::default()),
        };
        let prompt = bind("设置界面规则：收齐信件去码头", &spec, ctx.clone(), 0);
        let v = ReceiptSchema::identify(&schema(Mode::Conditions)).unwrap();
        assert!(check(&prompt));
        let (out, d) = resolve(
            &prompt,
            r#"{"rules":[{"field":"pickups","op":"ge","value":1,"text":"前往码头","id":"mail"}]}"#,
            v,
        )
        .unwrap();
        assert_eq!(out, spec);
        let mut next = d.definition.unwrap();
        assert_eq!(next.rules.pop().unwrap().text, "前往码头");
        assert_eq!(next, ctx.definition.unwrap());
        for raw in [
            r#"{"rules":[],"title":"malformed"}"#,
            r#"{"rules":[{"id":"x","field":"health","op":"ge","value":1,"text":"hp"}]}"#,
            r#"{"rules":[{"id":"x","field":"chapter","op":"ge","value":1,"requires":"x","text":"loop"}]}"#,
        ] {
            assert!(resolve(&prompt, raw, v).is_err());
        }
    }
    #[test]
    fn handset_dialogue_delta_only() {
        let s = program(5, View::Side);
        let before = UiProgram::default();
        let c = Draft {
            revision: 2,
            joint: false,
            definition: Some(before.clone()),
        };
        let text = bind("设计游戏UI：只换标题", &s, c.clone(), 3);
        let v = ReceiptSchema::identify(&schema(Mode::Design)).unwrap();
        assert!(check(&text) && super::super::requested(&text));
        let (next, d) = resolve(&text, r#"{"title":"南桥"}"#, v).unwrap();
        assert_eq!(s, next);
        assert_eq!(d.revision, 2);
        let mut expected = before;
        expected.title = "南桥".into();
        assert_eq!(d.definition, Some(expected));
        for invalid in [
            r#"{"fields":["health"]}"#,
            r#"{"title":"雨","title":"风"}"#,
            r#"{"title":null}"#,
            r#"{"title":"北海","seed":1}"#,
            r#"{"fields":["status","status"]}"#,
            r#"{"start":"<b>抢先</b>"}"#,
            "[]",
            "{}",
        ] {
            assert!(resolve(&text, invalid, v).is_err(), "{invalid}");
        }
        assert!(!check("设计游戏UI：标题"));
        assert!(!check(&format!("{text}x")));
        assert!(resolve(&text, r#"{"remove":true}"#, ReceiptSchema::Ui(Mode::Remove)).is_err());
        let remove = bind("移除游戏界面：恢复默认", &s, c, 3);
        assert_eq!(
            resolve(
                &remove,
                r#"{"remove":true}"#,
                ReceiptSchema::Ui(Mode::Remove)
            )
            .unwrap()
            .1
            .definition,
            None
        );
    }
    #[test]
    fn menu_and_free_canvas_roundtrip_through_one_candidate() {
        let s = program(5, View::Side);
        let mut d = Draft {
            revision: 0,
            joint: true,
            definition: Some(UiProgram::default()),
        };
        for (msg, m, answer) in [
            (
                "设置游戏菜单：加一个公告",
                Mode::Menu,
                r#"{"buttons":[{"action":"popup","label":"出行","body":"晴"}]}"#,
            ),
            (
                "自由布局：章节移到右下角",
                Mode::Canvas,
                r#"{"pins":[{"field":"chapter","pos":[1000,1000,450]}]}"#,
            ),
            (
                "设置界面规则：第一关显示提示",
                Mode::Conditions,
                r#"{"rules":[{"id":"r","field":"chapter","op":"eq","value":1,"text":"收集"}]}"#,
            ),
        ] {
            let text = bind(msg, &s, d, 0);
            let version = ReceiptSchema::identify(&schema(m)).unwrap();
            let (spec, draft) = resolve(&text, answer, version).unwrap();
            assert_eq!(s, spec);
            d = draft;
        }
        let u = d.definition.unwrap();
        assert_eq!(u.menu.buttons[0].body, "晴");
        assert_eq!(u.layout.pins[0].pos, [1000, 1000, 450]);
        assert_eq!(u.rules[0].text, "收集");
    }
    #[test]
    fn compass_prompt_and_old_numeric_receipt_share_only_the_canvas_contract() {
        let s = program(5, View::Side);
        let ui = UiProgram {
            fields: vec![Field::Title, Field::Status, Field::Pickups],
            ..UiProgram::default()
        };
        let msg = bind(
            "自由布局：关名在左上、状态在右上、收集数在右下",
            &s,
            Draft {
                definition: Some(ui),
                revision: 0,
                joint: true,
            },
            0,
        );
        let old = "sha256:152cdbc26cf10955b4195ea1285cce7c139378dbaea8fff180841104204a8a2c";
        let prior = ReceiptSchema::identify(old).unwrap();
        let latest = schema(Mode::Canvas);
        assert_ne!(old, latest);
        let current = ReceiptSchema::identify(&latest).unwrap();
        assert_eq!(current, prior);
        let cmd = r#"{"pins":[{"field":"title","pos":[0,0,470]},{"field":"status","pos":[1000,0,470]},{"field":"pickups","pos":[1000,1000,470]}]}"#;
        assert!(instructions(Mode::Canvas).contains(cmd));
        let (_, draft) = resolve(&msg, cmd, prior).unwrap();
        let u = draft.definition.unwrap();
        assert_eq!(u.layout.pins[2].pos, [1000, 1000, 470]);
        assert!(resolve(&msg, r#"{"buttons":[]}"#, prior).is_err());
        assert_eq!(
            resolve(&msg, &cmd.replace("[1000,0,470]", "[530,0,470]"), prior).unwrap_err(),
            "PLAY_UI_LAYOUT"
        );
    }
    #[test]
    fn layout_delta_preserves_old_receipts_and_does_not_patch_game() {
        let spec = program(5, View::Side);
        let mut u = UiProgram {
            fields: vec![Field::Title, Field::Pickups, Field::Chapter],
            ..Default::default()
        };
        let original = serde_json::to_string(&u).unwrap();
        assert!(!original.contains("layout"));
        assert_eq!(serde_json::from_str::<UiProgram>(&original).unwrap(), u);
        let edit = |u: &UiProgram, raw: &str| {
            let prompt = bind(
                "设置界面布局：调整收集条",
                &spec,
                Draft {
                    revision: 4,
                    joint: false,
                    definition: Some(u.clone()),
                },
                9,
            );
            let schema = ReceiptSchema::identify(&schema(Mode::Layout)).unwrap();
            assert!(check(&prompt));
            let (game, draft) = resolve(&prompt, raw, schema).unwrap();
            assert_eq!(game, spec);
            assert_eq!(draft.revision, 4);
            draft.definition.unwrap()
        };
        u = edit(
            &u,
            r#"{"tiles":[{"field":"pickups","dock":"bottom","wide":true,"meter":true}],"gap":7,"landscapeColumns":3}"#,
        );
        u = edit(
            &u,
            r#"{"tiles":[{"field":"pickups","center":true}],"order":["pickups","chapter","title"]}"#,
        );
        assert_eq!(u.fields[0], Field::Pickups);
        let t = u.layout.tile(Field::Pickups);
        assert!(t.wide && t.center && t.meter && t.bottom(Dock::Top));
        assert_eq!(u.layout.gap, 7);
        assert_eq!(u.layout.landscape_columns, 3);
        let d = Draft {
            revision: 4,
            joint: false,
            definition: Some(u.clone()),
        };
        let prompt = bind("修改游戏界面：移除收集数字", &spec, d, 9);
        let changed = resolve(
            &prompt,
            r#"{"fields":["chapter","title"]}"#,
            ReceiptSchema::Ui(Mode::Design),
        )
        .unwrap()
        .1
        .definition
        .unwrap();
        assert!(changed.layout.tiles.is_empty());
        assert_eq!(changed.layout.gap, 7);
        let cleared = edit(&u, r#"{"reset":true}"#);
        assert_eq!(cleared.fields, u.fields);
        assert!(!serde_json::to_string(&cleared).unwrap().contains("layout"));
    }
    #[test]
    fn layout_delta_is_closed_and_never_swallows_invalid_fields() {
        let spec = program(5, View::Side);
        let u = UiProgram::default();
        let msg = bind(
            "设置界面布局：只动第一个",
            &spec,
            Draft {
                revision: 0,
                joint: true,
                definition: Some(u.clone()),
            },
            0,
        );
        for invalid in [
            r#"{}"#,
            r#"{"gap":5}"#,
            r#"{"gap":null}"#,
            r#"{"gap":13}"#,
            r#"{"gap":2,"gap":3}"#,
            r#"{"landscapeColumns":4}"#,
            r#"{"reset":true,"gap":0}"#,
            r#"{"order":["chapter"]}"#,
            r#"{"order":["status","status"]}"#,
            r#"{"order":["status","title"]}"#,
            r#"{"tiles":[{"field":"status","meter":true}]}"#,
            r#"{"gap":2,"tiles":[]}"#,
            r#"{"tiles":[{"field":"health","center":true}]}"#,
            r#"{"tiles":[["chapter","bottom",true,false,true]]}"#,
            r#"{"tiles":[{"field":"chapter","wide":true},{"field":"chapter","meter":true}]}"#,
            r#"{"tiles":[{"field":"chapter","center":null}]}"#,
            r#"{"tiles":[{"field":"chapter","wide":true,"action":"start"}]}"#,
            r#"{"gap":1,"fields":["chapter"]}"#,
            r#"{"gap":4,"rules":[]}"#,
        ] {
            assert!(
                resolve(&msg, invalid, ReceiptSchema::Ui(Mode::Layout)).is_err(),
                "{invalid}"
            );
        }
        assert!(resolve(&msg, r#"{"gap":2}"#, ReceiptSchema::Ui(Mode::Design)).is_err());
        let bare = bind(
            "设置界面布局：改间距",
            &spec,
            Draft {
                revision: 0,
                joint: true,
                definition: None,
            },
            0,
        );
        assert!(!check(&bare));
    }
    #[test]
    fn design_pages_are_typed_and_bound() {
        let spec = program(5, View::Side);
        let msg = bind(
            "设计游戏界面：增加行囊页面",
            &spec,
            Draft {
                revision: 0,
                joint: true,
                definition: Some(UiProgram::default()),
            },
            0,
        );
        let raw = r#"{"pages":[{"id":"bag","title":"行囊","widgets":[{"id":"close","kind":"button","text":"返回","rect":[800,880,180,100],"action":"resume"}]}]}"#;
        let (game, draft) = resolve(&msg, raw, ReceiptSchema::Ui(Mode::Design)).unwrap();
        assert_eq!(game, spec);
        let ui = draft.definition.unwrap();
        assert_eq!(ui.pages[0].id, "bag");
        assert_eq!(
            ui.pages[0].widgets[0].action,
            Some(crate::gameplay::hud::pages::Action::Resume)
        );
        let bad = r#"{"pages":[{"id":"bag","title":"行囊","widgets":[{"id":"open","kind":"button","text":"打开","rect":[0,0,180,100],"action":{"openPage":"missing"}}]}]}"#;
        assert!(resolve(&msg, bad, ReceiptSchema::Ui(Mode::Design)).is_err());
    }
    #[test]
    fn compatible_fields_read_from_each_real_session() {
        for genre in 1..=19 {
            for view in [View::Top, View::Side, View::Isometric, View::Spatial] {
                let spec = program(genre, view);
                let session = spec
                    .game(Uuid::new_v4(), Uuid::new_v4())
                    .unwrap()
                    .start(Uuid::new_v4())
                    .unwrap();
                for f in Field::ALL {
                    let p = UiProgram {
                        fields: vec![f],
                        ..Default::default()
                    };
                    assert_eq!(
                        p.check(&spec).is_ok(),
                        f.read(&session, &spec, 0, 1).is_some(),
                        "{genre} {f:?}"
                    );
                }
                let d = Draft {
                    revision: 0,
                    joint: true,
                    definition: None,
                };
                let msg = bind("设计游戏界面：创建菜单和状态条", &spec, d, 0);
                assert!(msg.len() + instructions(Mode::Design).len() + 3 <= 4096);
                assert!(
                    resolve(
                        &msg,
                        r#"{"dock":"bottom","fields":["title","status"]}"#,
                        ReceiptSchema::Ui(Mode::Design)
                    )
                    .is_ok()
                );
            }
        }
    }
}
