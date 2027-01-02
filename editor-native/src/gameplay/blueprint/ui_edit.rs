//! UI 回执只含界面差异，不能借机修改关卡或伪造进度。原案来自已确认消息。
use super::{
    BAD, ReceiptSchema, Result, Spec,
    append::{MARK, PRIOR},
};
use crate::gameplay::hud::{
    Dock, Field, UiProgram,
    pages::{Action, Entrance, Listing, Page, Skin, Style, Widget},
};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Design,
    PreviousDesign,
    BeforeLiveDesign,
    BeforeLiveLayout,
    BeforeLiveConditions,
    // 仅从既有回执识别。新请求从不选择旧格式。
    LegacyDesign { pages: bool },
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
// 旧对话回读时沿用原来允许的字段集合。新请求只使用当前版本。
const OLD_BINDINGS: [(Mode, Mode, &str); 3] = [
    (Mode::BeforeLiveDesign, Mode::Design, "sha256:20ffc0824a04a7ce31e6f5694c66fce1a117f2cb177399c7f7752e21768cd740"),
    (Mode::BeforeLiveLayout, Mode::Layout, "sha256:1da3dfe483b3dfb5fa0fcba264265195ffce2978beaabf7903ee7c05aa14d6e7"),
    (Mode::BeforeLiveConditions, Mode::Conditions, "sha256:8d6ab16eda3bdccdf2f25446f4cd0a2f34956a84fac7937b55110b1168f7f6cc"),
];
pub(crate) fn instructions(m: Mode) -> &'static str {
    match m {
        Mode::BeforeLiveDesign => instructions(Mode::Design),
        Mode::BeforeLiveLayout => instructions(Mode::Layout),
        Mode::BeforeLiveConditions => instructions(Mode::Conditions),
        Mode::Canvas => {
            r#"只输出一行位置JSON。示例{"pins":[{"field":"title","pos":[0,0,470]},{"field":"status","pos":[1000,0,470]},{"field":"pickups","pos":[1000,1000,470]}]}。仅改指定读数，field限当前fields。关名title，状态status，收集数pickups。pos是三个整数[横向,纵向,宽度]，左/中/右和上/中/下分别为0/500/1000。右对齐总是1000，不要减宽度。宽度200至1000，47%写470。避免在270点画布上重叠，行高44。首次未提及读数按fields顺序分两列。仅取消自由布局回{"pins":[]}"#
        }
        Mode::Menu => {
            r#"仅输出一行紧凑JSON，设置游戏主菜单和暂停菜单的附加按钮。例{"buttons":[{"label":"介绍","action":"popup","body":"介绍文字"},{"label":"背包","action":"bag"},{"label":"商店","action":"shop"}],"coins":100,"items":[{"id":1,"name":"补给","price":10,"stock":5}]}。buttons按显示顺序完整替换，最多8个，label不重复不超过16字。action仅popup、bag、shop、help、settings，除popup外不重复。只有popup必带body，1到128字。商店须同时提供背包、非空商品和初始金币0到99999。最多12种商品，id和price为1到65535整数、stock为1到99整数、name不超过20字。省略字段保持原样。只用游戏币。开始和返回按钮已内置，不输出其他属性。"#
        }
        Mode::Design | Mode::PreviousDesign | Mode::LegacyDesign { .. } => {
            r##"只回改动JSON。title/intro/start/win/lose限28/88/12/30/30字。surface/ink/accent对比#RRGGBB，size12-22,corner0-20,columns1-3,dock:top/bottom,motion布尔。fields选1-6不同值chapter,title,genre,status,steps；适用时加failures,pickups,health,speed,laps,stamina。战斗allies队友/hostiles敌数/readyIn冷却帧，赛车rank名次/gates过门。新建用{"pages":[{"id":"h","title":"主页","widgets":[{"id":"b","kind":"text","text":"甲","rect":[0,0,300,90]}]}]}。8页各32项,id小写,rect千分xy宽高(≥80×40)。页可设transition:{"effect":"fade","ms":240}(fade/slide/zoom,80-800)，overlay:true游戏叠加禁close/resume/list。kind为text/button/bar/panel/image/list/map/gauge/clock/score/steps/quest。text绑field可选，bar/gauge绑已选chapter/pickups/stamina/health/gates。button和选项action仅{"openPage":"页id"}或close/resume/menu/help/settings或已配popup/bag/shop/{"showPopup":"标签"}。image配image:{"art":"frame","fit":"nine","border":[12,12,12,12]}，art可frame/star/heart/badge或已有png，fit为contain/cover/stretch/nine，仅nine给左上右下切边。list≥500×220,list设columns1-3和source:choices需choices:[{"label":"返回","action":"close"}]，或fields/chapters/roster/已配bag/shop无choices。局部pageEdits:[{"id":"h","edits":[{"id":"b","text":"乙"}]}]，页改title/transition/overlay/edits/add加控件/remove删id/order层序id；建页create:true删页drop:true。按id改text/rect/field/action/image/list/style，unbind:true解绑文字。style可size12-32,align:left/center/right,ink,fill,corner。"##
        }
        Mode::Layout => {
            r#"只修改已有游戏HUD的排版。只返回一行紧凑JSON，只回变化项，不能改数据绑定、颜色、提示、关卡或玩法。例{"gap":6,"landscapeColumns":3,"tiles":[{"field":"chapter","dock":"top","meter":true},{"field":"status","dock":"bottom","wide":true,"center":true}]}。gap间距0到12，landscapeColumns横屏列数1到3或0跟随通用列数。tiles为局部修改数组，仅用现有ui.definition.fields中的英文id，标题title、状态status、收集数pickups、关卡号chapter。每项必须给field且不重复，dock可为top顶部、bottom底部、inherit随全局，wide独占整行，center居中，meter在文字下画实时进度条（仅chapter、pickups、stamina、gates本圈过门、health玩家合计生命）。未要求的属性省略。明确要求重排时才给order数组，完整排列所有原有fields。恢复默认排版只回{"reset":true}。不得复制示例中未要求的更改。"#
        }
        Mode::Conditions => {
            r#"只为已有游戏界面设置条件提示。仅回一行JSON，例{"rules":[{"id":"a","field":"chapter","op":"eq","value":1,"text":"出发"},{"id":"b","field":"pickups","op":"ge","value":1,"requires":"a","text":"已收集"}]}。这是完整替换，空数组表示明确清空，最多8项。id为1至16位唯一英文数字下划线。field为chapter(从1起的关号)或steps(操作数)，所有关适用时还可用平台failures或pickups、战场health或allies存活队友或hostiles存活敌人或readyIn主角攻击剩余冷却帧、赛车speed或laps或rank名次或gates本圈已过门数、攀爬stamina。op为eq相等/ge至少/le至多；value为非负整数，text为1至24字，requires可省略，只能引用前面一项的id。多项满足时显示最后一条。仅界面显示，不能操作游戏。"#
        }
        Mode::Remove => r#"只恢复原生界面，返回{"remove":true}。不要修改玩法或进度。"#,
    }
}
const DESIGN_EDIT: &str = "sha256:3dc38c016b4b9d5cd8d2d697d362ca52810b79307d2e7cb02cc3c4914bc69e8a";
const DESIGN_BASE: &str = "sha256:0fe6bd67a08b39616f623b5687df676b6c09be75191819c91d4a704c9bec520e";
const DESIGN_PAGES: &str =
    "sha256:d89ed0616779627ac15998033c884f51577f9bd7fa5a063f7f3f7f033d509a06";
pub(crate) fn schema(m: Mode) -> String {
    if let Some((_, _, hash)) = OLD_BINDINGS.into_iter().find(|x| x.0 == m) {
        return hash.into();
    }
    if m == Mode::PreviousDesign {
        return DESIGN_EDIT.into();
    }
    if let Mode::LegacyDesign { pages } = m {
        return (if pages { DESIGN_PAGES } else { DESIGN_BASE }).into();
    }
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-ui-delta/1\n{}", instructions(m)))
    )
}
pub(super) fn identify(hash: &str) -> Option<Mode> {
    if let Some((old, _, _)) = OLD_BINDINGS.into_iter().find(|x| x.2 == hash) {
        return Some(old);
    }
    // 旧版只少了方位示例，位置数据合同未变。仅回读这份已知摘要，仍严格校验原始请求。
    if hash == "sha256:152cdbc26cf10955b4195ea1285cce7c139378dbaea8fff180841104204a8a2c" {
        return Some(Mode::Canvas);
    }
    // 旧回执仍能复核，但不能把新增的局部修改伪装成旧请求的返回。
    if hash == DESIGN_EDIT {
        return Some(Mode::PreviousDesign);
    }
    if matches!(hash, DESIGN_BASE | DESIGN_PAGES) {
        return Some(Mode::LegacyDesign {
            pages: hash == DESIGN_PAGES,
        });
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
// 标量只改点名字段。页面整体替换和局部编辑互斥，避免无意覆盖未指定页面。
macro_rules! patch {
    ($($k:ident:$t:ty),+) => {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields, rename_all = "camelCase")]
        struct Patch {
            $(#[serde(default, deserialize_with="present")] $k:Option<$t>,)+
            #[serde(default, deserialize_with="present")]
            pages: Option<Vec<Object<Page>>>,
            #[serde(default, deserialize_with="present")]
            page_edits: Option<Vec<Object<PageRow>>>,
        }
        impl Patch {
            fn apply(self, mut target: UiProgram, mode: Mode) -> Result<UiProgram> {
                if self.pages.is_none() && self.page_edits.is_none() $(&&self.$k.is_none())+ {
                    return Err(BAD);
                }
                $(if let Some(v) = self.$k {target.$k=v;})+
                match (self.pages,self.page_edits) {
                    (Some(pages),None) if !matches!(mode,Mode::LegacyDesign{pages:false}) => {
                        target.pages=pages.into_iter().map(|Object(p)|p).collect();
                        if matches!(mode,Mode::LegacyDesign{..}) && target.pages.iter()
                            .flat_map(|p|&p.widgets).any(|w|w.style!=Style::default()) {
                            return Err(BAD);
                        }
                    }
                    (None,Some(edits)) if matches!(mode,Mode::Design|Mode::PreviousDesign) => edit_pages(&mut target,edits)?,
                    (None,None)=>(),
                    _=>return Err(BAD),
                }
                Ok(target)
            }
        }
    }
}
patch!(title:String,intro:String,start:String,win:String,lose:String,surface:String,ink:String,accent:String,
 size:u8,corner:u8,dock:Dock,columns:u8,fields:Vec<Field>,motion:bool);
/// 仅接受具名对象，拒绝位置数组，避免错序回执被当作合法修改。
struct Object<T>(T);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        crate::gameplay::encounter::object(d).map(Self)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageRow {
    id: String,
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    transition: Option<Object<Entrance>>,
    #[serde(default)]
    stop: bool,
    #[serde(default)]
    create: bool,
    #[serde(default)]
    drop: bool,
    #[serde(default, deserialize_with = "present")]
    order: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    overlay: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    background: Option<String>,
    #[serde(default, deserialize_with = "present")]
    edits: Option<Vec<Object<WidgetRow>>>,
    #[serde(default, deserialize_with = "present")]
    add: Option<Vec<Object<Widget>>>,
    #[serde(default, deserialize_with = "present")]
    remove: Option<Vec<String>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WidgetRow {
    id: String,
    #[serde(default, deserialize_with = "present")]
    text: Option<String>,
    #[serde(default, deserialize_with = "present")]
    rect: Option<[u16; 4]>,
    #[serde(default, deserialize_with = "present")]
    field: Option<Field>,
    #[serde(default, deserialize_with = "present")]
    action: Option<Action>,
    #[serde(default, deserialize_with = "present")]
    style: Option<Object<Style>>,
    #[serde(default, deserialize_with = "present")]
    image: Option<Object<Skin>>,
    #[serde(default, deserialize_with = "present")]
    list: Option<Object<Listing>>,
    #[serde(default)]
    unbind: bool,
}
impl WidgetRow {
    fn apply(self, w: &mut Widget) -> Result<()> {
        if self.unbind && self.field.is_some() {
            return Err(BAD);
        }
        let old = w.clone();
        if let Some(v) = self.text {
            w.text = v;
        }
        if let Some(v) = self.rect {
            w.rect = v;
        }
        if self.unbind || self.field.is_some() {
            w.field = self.field;
        }
        if let Some(v) = self.action {
            w.action = Some(v);
        }
        if let Some(Object(s)) = self.image {
            w.image = Some(s);
        }
        if let Some(Object(s)) = self.list {
            w.list = Some(s);
        }
        if let Some(Object(s)) = self.style {
            // 未点名样式不变，避免只改字号时覆盖作者配色。
            if s == Style::default() {
                return Err(BAD);
            }
            w.style.size = s.size.or(w.style.size);
            w.style.align = s.align.or(w.style.align);
            w.style.corner = s.corner.or(w.style.corner);
            if s.fill.is_some() {
                w.style.fill = s.fill;
            }
            if s.ink.is_some() {
                w.style.ink = s.ink;
            }
        }
        if old == *w {
            return Err(BAD);
        }
        Ok(())
    }
}
/// 仅在副本上按稳定 id 处理，每个目标最多出现一次，不能先删再用同名控件替换。
fn edit_pages(def: &mut UiProgram, edits: Vec<Object<PageRow>>) -> Result<()> {
    use std::collections::BTreeSet;
    if edits.is_empty() || edits.len() > 16 {
        return Err(BAD);
    }
    let mut seen = BTreeSet::new();
    for Object(e) in edits {
        if !seen.insert(e.id.clone())
            || e.edits.as_ref().is_some_and(Vec::is_empty)
            || e.remove.as_ref().is_some_and(Vec::is_empty)
            || e.add.as_ref().is_some_and(Vec::is_empty)
        {
            return Err(BAD);
        }
        // 增删、改绑和排序都在副本中进行，整批结束后再核对跨页引用。
        if e.drop {
            if e.create
                || e.title.is_some()
                || e.order.is_some()
                || e.stop
                || e.transition.is_some()
                || e.overlay.is_some()
                || e.background.is_some()
                || e.add.is_some()
                || e.edits.is_some()
                || e.remove.is_some()
            {
                return Err(BAD);
            }
            let at = def.pages.iter().position(|p| p.id == e.id).ok_or(BAD)?;
            def.pages.remove(at);
            continue;
        }
        if e.create {
            if def.page(&e.id).is_some()
                || e.title.is_none()
                || e.remove.is_some()
                || e.edits.is_some()
            {
                return Err(BAD);
            }
            def.pages.push(Page {
                id: e.id.clone(),
                title: String::new(),
                background: None,
                transition: None,
                overlay: false,
                widgets: vec![],
            });
        }
        let page = def.pages.iter_mut().find(|p| p.id == e.id).ok_or(BAD)?;
        let original = page.clone();
        if e.stop && e.transition.is_some() {
            return Err(BAD);
        }
        if e.stop {
            page.transition = None
        }
        if let Some(Object(v)) = e.transition {
            page.transition = Some(v)
        }
        if let Some(v) = e.overlay {
            page.overlay = v
        }
        if let Some(v) = e.background {
            page.background = Some(v)
        }
        let mut touched = BTreeSet::new();
        for Object(change) in e.edits.into_iter().flatten() {
            if !touched.insert(change.id.clone()) {
                return Err(BAD);
            }
            let w = page
                .widgets
                .iter_mut()
                .find(|w| w.id == change.id)
                .ok_or(BAD)?;
            change.apply(w)?;
        }
        for id in e.remove.into_iter().flatten() {
            if !touched.insert(id.clone()) {
                return Err(BAD);
            }
            let j = page.widgets.iter().position(|w| w.id == id).ok_or(BAD)?;
            page.widgets.remove(j);
        }
        for Object(w) in e.add.into_iter().flatten() {
            if !touched.insert(w.id.clone()) || page.widgets.iter().any(|old| old.id == w.id) {
                return Err(BAD);
            }
            page.widgets.push(w);
        }
        if let Some(order) = e.order {
            if order.len() != page.widgets.len() || order.is_empty() {
                return Err(BAD);
            }
            let mut remaining = std::mem::take(&mut page.widgets);
            for id in order {
                let at = remaining.iter().position(|w| w.id == id).ok_or(BAD)?;
                page.widgets.push(remaining.remove(at));
            }
        }
        if *page == original && e.title.as_ref().is_none_or(|t| t == &page.title) {
            return Err(BAD);
        }
        if let Some(title) = e.title {
            page.title = title;
        }
    }
    Ok(())
}
pub(crate) fn resolve(text: &str, answer: &str, revision: ReceiptSchema) -> Result<(Spec, Draft)> {
    let ReceiptSchema::Ui(m) = revision else {
        return Err(BAD);
    };
    let old = OLD_BINDINGS.into_iter().find(|x| x.0 == m);
    let legacy_fields = old.is_some() || matches!(m, Mode::PreviousDesign | Mode::LegacyDesign { .. });
    let m = old.map_or(m, |x| x.1);
    let request_mode = if matches!(m, Mode::PreviousDesign | Mode::LegacyDesign { .. }) {
        Mode::Design
    } else {
        m
    };
    let Context { spec, mut ui } = base(text, request_mode)?;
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
    if m == Mode::Design {
        // 限定嵌套的对象形状。serde 结构体默认也接受匿名数组，不能将错序列表当作操作。
        let v: serde_json::Value = serde_json::from_str(raw).map_err(|_| BAD)?;
        for page in ["pages", "pageEdits"]
            .iter()
            .flat_map(|k| v[*k].as_array())
            .flatten()
        {
            if page.get("transition").is_some_and(|v| !v.is_object()) {
                return Err(BAD);
            }
            for w in ["widgets", "add", "edits"]
                .iter()
                .flat_map(|k| page[*k].as_array())
                .flatten()
            {
                if !w.is_object()
                    || ["image", "list", "style"]
                        .iter()
                        .any(|k| w.get(*k).is_some_and(|v| !v.is_object()))
                    || w["list"]["choices"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| !v.is_object()))
                    || w["image"]["art"].get("png").is_some_and(|v| !v.is_object())
                {
                    return Err(BAD);
                }
            }
        }
    }
    // 新属性不得经旧的模型回执进入，包含显式 false 或空值也拒绝。
    if matches!(m, Mode::PreviousDesign | Mode::LegacyDesign { .. }) {
        let v: serde_json::Value = serde_json::from_str(raw).map_err(|_| BAD)?;
        if ["pages", "pageEdits"].iter().any(|&k| {
            v.get(k).and_then(|x| x.as_array()).is_some_and(|pages| {
                pages.iter().any(|p| {
                    ["transition", "overlay", "stop", "create", "drop", "order"]
                        .iter()
                        .any(|&name| p.get(name).is_some())
                        || (k == "pageEdits" && p.get("background").is_some())
                })
            })
        }) {
            return Err(BAD);
        }
    }
    let next = match m {
        Mode::BeforeLiveDesign | Mode::BeforeLiveLayout | Mode::BeforeLiveConditions => return Err(BAD),
        Mode::Canvas => {
            let mut def = ui.definition.clone().ok_or(BAD)?;
            def.layout.patch_pins(&def.fields, raw)?;
            def.check(&spec)?;
            Some(def)
        }
        Mode::Menu => {
            let mut def = ui.definition.clone().unwrap_or_default();
            def.menu = def.menu.apply(raw)?;
            def.check_edit(&spec)?;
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
        Mode::Design | Mode::PreviousDesign | Mode::LegacyDesign { .. } => {
            let change: Patch = serde_json::from_str(raw).map_err(|_| BAD)?;
            let mut def = change.apply(ui.definition.clone().unwrap_or_default(), m)?;
            // 读数重排保留局部布局，已删字段不能留在布局里或在以后添加时复活。
            def.layout.tiles.retain(|t| def.fields.contains(&t.field));
            if !def.layout.valid_pins(&def.fields) {
                def.layout.pins.clear()
            }
            // 只接受当前版本已有的项目图片。即使知道别的文件的摘要，也不能让模型读取它。
            let previous = ui
                .definition
                .as_ref()
                .map(UiProgram::pngs)
                .transpose()?
                .unwrap_or_default();
            if def
                .pngs()?
                .iter()
                .any(|(id, pixels)| previous.get(id) != Some(pixels))
            {
                return Err(BAD);
            }
            if m != Mode::Design
                && def.pages.iter().any(|p| {
                    p.transition.is_some()
                        || p.overlay
                        || p.widgets.iter().any(|w| {
                            matches!(&w.action, Some(Action::ShowPopup(_)))
                                || !matches!(
                                    w.kind,
                                    super::super::hud::pages::Kind::Text
                                        | super::super::hud::pages::Kind::Button
                                        | super::super::hud::pages::Kind::Panel
                                        | super::super::hud::pages::Kind::Bar
                                )
                        })
                })
            {
                return Err(BAD);
            }
            if matches!(m, Mode::Design | Mode::PreviousDesign) {
                def.check_edit(&spec)?;
            } else {
                def.check(&spec)?;
            }
            Some(def)
        }
    };
    if legacy_fields && let Some(def) = &next {
        let added = |f: Field| matches!(f, Field::Allies | Field::Hostiles | Field::ReadyIn | Field::Rank | Field::Gates);
        if def.fields.iter().copied().any(added) || def.rules.iter().any(|r| added(r.field)) {
            return Err(BAD);
        }
    }
    if ui.definition == next {
        return Err(BAD);
    }
    ui.definition = next;
    Ok((spec, ui))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::{View, hud::pages::Kind};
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
    fn live_race_data_survives_a_dialogue_roundtrip_but_cannot_enter_old_receipts() {
        let spec = program(19, View::Top);
        let ctx = Draft { revision: 0, joint: true, definition: Some(UiProgram::default()) };
        let text = bind("设置界面规则：第一名显示领先", &spec, ctx.clone(), 0);
        let answer = r#"{"rules":[{"field":"rank","op":"eq","value":1,"id":"first","text":"领先"}]}"#;
        let new = ReceiptSchema::identify(&schema(Mode::Conditions)).unwrap();
        let (_, draft) = resolve(&text, answer, new).unwrap();
        let session = spec.game(Uuid::new_v4(),Uuid::new_v4()).unwrap().start(Uuid::new_v4()).unwrap();
        assert!(draft.definition.unwrap().trace(&session, 0)[0]);
        let old = ReceiptSchema::identify(&schema(Mode::BeforeLiveConditions)).unwrap();
        assert!(resolve(&text, answer, old).is_err());
        assert!(resolve(&text, &answer.replace("rank","laps"), old).is_ok());
        let panel = bind("生成游戏界面：显示名次和本圈过门", &spec, ctx, 0);
        let fields = r#"{"fields":["rank","gates"]}"#;
        let (_, draft) = resolve(&panel, fields, ReceiptSchema::Ui(Mode::Design)).unwrap();
        assert_eq!(draft.definition.unwrap().fields,[Field::Rank, Field::Gates]);
        assert!(resolve(&panel, fields, ReceiptSchema::Ui(Mode::BeforeLiveDesign)).is_err());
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
    fn page_edits_merge_locally_and_reject_dangling_targets() {
        let spec = program(5, View::Side);
        let page = |id: &str| Page {
            id: id.into(),
            title: "页".into(),
            background: None,
            transition: None,
            overlay: false,
            widgets: vec![
                Widget {
                    style: Style::default(),
                    image: None,
                    list: None,
                    id: "old".into(),
                    kind: Kind::Panel,
                    text: String::new(),
                    field: None,
                    rect: [0, 0, 200, 80],
                    action: None,
                },
                Widget {
                    style: Style::default(),
                    image: None,
                    list: None,
                    id: "close".into(),
                    kind: Kind::Button,
                    text: "返回".into(),
                    field: None,
                    rect: [800, 880, 180, 100],
                    action: Some(Action::Resume),
                },
            ],
        };
        let mut ui = UiProgram::default();
        ui.pages = vec![page("bag"), page("shop")];
        let text = bind(
            "修改游戏界面：改行囊标题",
            &spec,
            Draft {
                revision: 0,
                joint: true,
                definition: Some(ui.clone()),
            },
            0,
        );
        let v = ReceiptSchema::Ui(Mode::Design);
        let (game, draft) = resolve(
            &text,
            r#"{"pageEdits":[{"id":"bag","title":"背包","edits":[{"id":"close","text":"回去","rect":[700,880,180,100]}],"add":[{"id":"hint","kind":"text","text":"提示","rect":[20,20,400,80]}],"remove":["old"]}]}"#,
            v,
        )
        .unwrap();
        assert_eq!(game, spec);
        let next = draft.definition.unwrap();
        // 未点名的页和控件顺序原样保留，新增控件追加在末尾。
        assert_eq!(next.pages[1], ui.pages[1]);
        assert_eq!(next.pages[0].title, "背包");
        let ids: Vec<_> = next.pages[0]
            .widgets
            .iter()
            .map(|w| w.id.as_str())
            .collect();
        assert_eq!(ids, ["close", "hint"]);
        assert_eq!(next.pages[0].widgets[0].text, "回去");
        assert_eq!(next.pages[0].widgets[0].rect, [700, 880, 180, 100]);
        for bad in [
            r#"{"pageEdits":[]}"#,
            r#"{"pageEdits":[{"id":"bag"}]}"#,
            r#"{"pageEdits":[{"id":"bag","title":"x"}],"pages":[]}"#,
            r#"{"pageEdits":[{"id":"bag","title":"x"},{"id":"bag","title":"y"}]}"#,
            r#"{"pageEdits":[{"id":"missing","title":"x"}]}"#,
            r#"{"pageEdits":[{"id":"bag","edits":[{"id":"nope","text":"x"}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","edits":[{"id":"close"}]}]}"#,
            r##"{"pageEdits":[{"id":"bag","edits":[{"id":"close","color":"#FFF"}]}]}"##,
            r#"{"pageEdits":[{"id":"bag","edits":[{"id":"close","rect":[900,900,200,200]}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","edits":[{"id":"close","rect":[1,2,3]}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","add":[{"id":"close","kind":"text","rect":[0,0,100,100]}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","remove":["close"],"edits":[{"id":"close","text":"x"}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","remove":["close","close"]}]}"#,
            r#"{"pageEdits":[{"id":"bag","title":"x","remove":[]}]}"#,
            r#"{"pageEdits":[{"id":"bag","edits":[{"id":"close","action":{"openPage":"missing"}}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","add":[{"id":"hp","kind":"bar","field":"status","rect":[0,0,400,80]}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","add":[{"id":"b","kind":"button","text":"商店","rect":[0,0,200,80],"action":"shop"}]}]}"#,
            r#"{"pageEdits":[{"id":"bag","edits":[{"id":"close","text":"返回"}]}]}"#,
            r#"{"pageEdits":[["bag","x"]]}"#,
            r#"{"pageEdits":[{"id":"bag","edits":[["close","x"]]}]}"#,
        ] {
            assert!(resolve(&text, bad, v).is_err(), "{bad}");
        }
        // 旧回执按原有能力回读，不能用它进入新增的局部修改入口。
        let old = "sha256:d89ed0616779627ac15998033c884f51577f9bd7fa5a063f7f3f7f033d509a06";
        assert_eq!(identify(old), Some(Mode::LegacyDesign { pages: true }));
        assert_eq!(identify(&schema(Mode::Design)), Some(Mode::Design));
        assert_ne!(old, schema(Mode::Design));
        let prior = ReceiptSchema::identify(old).unwrap();
        assert!(
            resolve(
                &text,
                r#"{"pageEdits":[{"id":"shop","title":"小店"}]}"#,
                prior
            )
            .is_err()
        );
        assert!(resolve(&text, r#"{"title":"新标题"}"#, prior).is_ok());
        let oldest = ReceiptSchema::identify(DESIGN_BASE).unwrap();
        assert!(resolve(&text, r#"{"pages":[]}"#, oldest).is_err());
        assert!(resolve(&text, r#"{"title":"新标题"}"#, oldest).is_ok());
        assert!(instructions(Mode::Design).len() <= 1650);
    }
    #[test]
    fn dialogue_preserves_unmentioned_style_and_prevents_dead_shop_buttons() {
        let spec = program(5, View::Isometric);
        let mut ui = UiProgram::default();
        ui.menu = ui
            .menu
            .apply(r#"{"buttons":[{"action":"bag","label":"背包"}]}"#)
            .unwrap();
        ui.pages=serde_json::from_str(r##"[{"id":"guide","title":"旅行手册","widgets":[
            {"id":"bag","kind":"button","action":"bag","text":"查看背包","rect":[150,200,700,120],
              "style":{"ink":"#000000","fill":"#FCE691","corner":12}},
            {"id":"chapter","kind":"text","text":"当前章节","field":"chapter","rect":[10,10,500,100]}]}]"##).unwrap();
        let before = Draft {
            revision: 3,
            joint: false,
            definition: Some(ui.clone()),
        };
        let msg = bind(
            "修改游戏界面：背包按钮文字大一些，章节改为固定文字",
            &spec,
            before.clone(),
            4,
        );
        assert!(msg.len() + instructions(Mode::Design).len() + 3 <= 4096);
        let reply = r#"{"pageEdits":[{"id":"guide","edits":[{"id":"bag","style":{"size":20}},{"id":"chapter","text":"欢迎","unbind":true}]}]}"#;
        let v = ReceiptSchema::Ui(Mode::Design);
        let (_, updated) = resolve(&msg, reply, v).unwrap();
        ui.pages[0].widgets[0].style.size = Some(20);
        ui.pages[0].widgets[1].field = None;
        ui.pages[0].widgets[1].text = "欢迎".into();
        assert_eq!(updated.definition, Some(ui));
        assert_eq!(updated.revision, 3);
        let menu = bind("修改游戏菜单：去掉背包", &spec, before, 4);
        assert!(resolve(&menu, r#"{"buttons":[]}"#, ReceiptSchema::Ui(Mode::Menu)).is_err());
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

    #[test]
    fn components_keep_bound_art_and_limit_historical_replies() {
        let spec = program(5, View::Side);
        let first = bind(
            "设计游戏UI：绘制原生玩家乐园界面",
            &spec,
            Draft {
                joint: true,
                revision: 0,
                definition: None,
            },
            0,
        );
        let v = ReceiptSchema::Ui(Mode::Design);
        let raw = r#"{"pages":[{"id":"live","title":"实时","overlay":true,"transition":{"effect":"slide","ms":320},"widgets":[
          {"kind":"image","id":"tile","image":{"art":"frame","fit":"nine","border":[10,4,10,8]},"rect":[0,0,400,150]},
          {"kind":"gauge","id":"round","field":"chapter","rect":[40,10,300,110]},
          {"kind":"map","id":"map","rect":[600,0,400,350]}]},
          {"id":"tools","title":"选单","widgets":[{"id":"p","kind":"list","rect":[20,100,950,800],"list":{"source":"choices","columns":2,"choices":[{"label":"查看","action":{"openPage":"live"}}]}}]}]}"#;
        let (unchanged, mut draft) = resolve(&first, raw, v).unwrap();
        assert_eq!(spec, unchanged);
        let legacy = ReceiptSchema::identify(DESIGN_EDIT).unwrap();
        assert_eq!(identify(DESIGN_EDIT), Some(Mode::PreviousDesign));
        assert!(resolve(&first, raw, legacy).is_err());
        let bound = bind("修改游戏界面：改为淡入", &spec, draft.clone(), 0);
        let change = r#"{"pageEdits":[{"id":"live","transition":{"effect":"fade","ms":460}}]}"#;
        let (_, changed) = resolve(&bound, change, v).unwrap();
        assert_eq!(
            changed.definition.as_ref().unwrap().pages[1],
            draft.definition.as_ref().unwrap().pages[1]
        );
        assert!(resolve(&bound, change, legacy).is_err());
        assert!(
            resolve(
                &bound,
                r#"{"pageEdits":[{"id":"tools","title":"改名"}]}"#,
                legacy
            )
            .is_err()
        );
        for bad in [
            raw.replace("10,4,10,8", "62,4,10,8"),
            raw.replace("320", "900"),
            raw.replace("950,800", "90,100"),
            raw.replace("chapter", "status"),
            raw.replace("openPage", "eval"),
            raw.replace("openPage\":\"live", "openPage\":\"tools"),
            raw.replace("\"art\":\"frame\"", "\"art\":\"https://invalid\""),
            raw.replace("\"columns\":2", "\"columns\":8"),
            raw.replace("\"id\":\"tools\"", "\"id\":\"tools\",\"overlay\":true"),
        ] {
            assert!(resolve(&first, &bad, v).is_err(), "{bad}")
        }
        let insert = r#"{"pageEdits":[{"id":"about","create":true,"title":"说明","add":[{"kind":"text","id":"hello","rect":[0,0,950,100],"text":"欢迎"}]},{"id":"live","order":["round","map","tile"]}]}"#;
        let (_, extended) = resolve(&bound, insert, v).unwrap();
        let def = extended.definition.as_ref().unwrap();
        assert_eq!(def.pages[0].widgets[0].id, "round");
        assert_eq!(def.pages[2].title, "说明");
        assert!(resolve(&bound, &insert.replace("\"map\"", "\"round\""), v).is_err());
        assert!(resolve(&bound, r#"{"pageEdits":[{"id":"live","drop":true}]}"#, v).is_err());
        let (_, less) =
            resolve(&bound, r#"{"pageEdits":[{"id":"tools","drop":true}]}"#, v).unwrap();
        assert_eq!(less.definition.unwrap().pages.len(), 1);
        let widget = &mut draft.definition.as_mut().unwrap().pages[0].widgets[0];
        widget.image.as_mut().unwrap().art = crate::gameplay::hud::pages::Artwork::Png {
            hash: "a".repeat(64),
            pixels: [64, 64],
        };
        let bound = bind("修改游戏界面：改为平铺", &spec, draft, 0);
        let edit = r#"{"pageEdits":[{"id":"live","edits":[{"id":"tile","image":{"fit":"stretch","art":{"png":{"hash":"HASH","pixels":[64,64]}}}}]}]}"#;
        assert!(resolve(&bound, &edit.replace("HASH", &"a".repeat(64)), v).is_ok());
        assert!(resolve(&bound, &edit.replace("HASH", &"b".repeat(64)), v).is_err());
    }
}
