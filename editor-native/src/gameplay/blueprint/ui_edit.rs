//! UI 回执只含界面差异，不能借机修改关卡或伪造进度。原案来自已确认消息。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    append::{MARK, PRIOR},
};
use crate::gameplay::hud::{Dock, Field, UiProgram};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Design,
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
        "设置界面规则" | "设置游戏提示" | "设置界面提示" => {
            Some(Mode::Conditions)
        }
        "移除游戏ui" | "移除游戏界面" => Some(Mode::Remove),
        _ => None,
    }
}
pub(crate) fn instructions(m: Mode) -> &'static str {
    match m {
        Mode::Design => {
            r##"你是游戏内界面设计器。仅回一行紧凑JSON，不要代码块。根据用户意图和作品风格设计可玩界面。可用字段示例{"title":"星港","intro":"点亮信标，找到归途","start":"启航","win":"抵达","lose":"再试一次","surface":"#102638","ink":"#FFFFFF","accent":"#F8CE54","size":15,"corner":10,"columns":2,"dock":"top","motion":true,"fields":["chapter","status"]}。修改已有界面只回变化字段，不要回复原案。文字长度上限依次28、88、12、30、30字。surface是底色，ink和accent均需与底色高对比，建议深底浅字。字号12至22，圆角0至20，列数1至3，dock为top或bottom。fields为1至6个不同读数，可用chapter、title、genre、status（实时玩法数据）、steps。仅所有关都适用时可用平台跳跃failures和pickups、战场health、赛车speed和laps、攀爬stamina。禁改玩法、操作、工程或增加字段。"##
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
    [Mode::Design, Mode::Remove, Mode::Conditions]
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
    if mode(request) != Some(m) || (m != Mode::Design && ctx.ui.definition.is_none()) {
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
 size:u8,corner:u8,dock:Dock,columns:u8,fields:Vec<Field>,motion:bool);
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
            let def = change.apply(ui.definition.clone().unwrap_or_default())?;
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
