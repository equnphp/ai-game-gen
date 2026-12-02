//! 按设计的 system-ui 回退选择本机无衬线字体。Android 的简繁中日韩常共享同一 TTC 的不同字面。
use egui::{Context, FontData, FontDefinitions, FontFamily};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, OnceLock},
};

const SCRIPTS: [&str; 5] = ["latin", "zh-Hans", "zh-Hant", "ja", "ko"];
static FACES: OnceLock<BTreeMap<&'static str, Arc<FontData>>> = OnceLock::new();

fn system_faces() -> BTreeMap<&'static str, Arc<FontData>> {
    let mut faces = BTreeMap::new();
    let mut files = BTreeMap::<String, Arc<Vec<u8>>>::new();
    let Ok(xml) = fs::read_to_string("/system/etc/fonts.xml") else {
        return faces;
    };
    let Ok(doc) = roxmltree::Document::parse(&xml) else {
        return faces;
    };
    for family in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("family"))
    {
        let lang = family.attribute("lang").unwrap_or_default();
        let script = if family.attribute("name") == Some("sans-serif") {
            "latin"
        } else if let Some(script) = SCRIPTS[1..]
            .iter()
            .find(|s| lang.split([',', ' ']).any(|l| l == **s))
        {
            *script
        } else {
            continue;
        };
        if faces.contains_key(script) {
            continue;
        }
        let entry = family.children().find(|n| {
            n.has_tag_name("font")
                && n.attribute("weight").unwrap_or("400") == "400"
                && n.attribute("style").unwrap_or("normal") == "normal"
                && n.attribute("fallbackFor").is_none()
        });
        let Some(font) = entry else { continue };
        let Some(name) = font.text().map(str::trim) else {
            continue;
        };
        if Path::new(name).file_name().and_then(|f| f.to_str()) != Some(name) {
            continue;
        }
        // 字体名称和集合索引从同一个系统配置读取，避免把日文字形用于简体/繁体界面。
        let Ok(index) = font.attribute("index").unwrap_or("0").parse::<u32>() else {
            continue;
        };
        if !files.contains_key(name) {
            let Ok(bytes) = fs::read(Path::new("/system/fonts").join(name)) else {
                continue;
            };
            files.insert(name.to_owned(), Arc::new(bytes));
        }
        faces.insert(
            script,
            Arc::new(FontData::from_blob(files[name].clone(), index)),
        );
    }
    faces
}

pub(super) fn apply(ctx: &Context, locale: usize) {
    let faces = FACES.get_or_init(system_faces);
    if faces.is_empty() {
        return;
    }
    let selected = match locale {
        2 => "zh-Hant",
        3 => "ja",
        4 => "ko",
        _ => "zh-Hans",
    };
    let mut defs = FontDefinitions::default();
    let mut preferred = Vec::new();
    for script in ["latin", selected, "zh-Hans", "zh-Hant", "ja", "ko"] {
        let key = format!("android-{script}");
        if let Some(face) = faces.get(script)
            && !defs.font_data.contains_key(&key)
        {
            defs.font_data.insert(key.clone(), Arc::clone(face));
            preferred.push(key);
        }
    }
    defs.families
        .entry(FontFamily::Monospace)
        .or_default()
        .extend(
            preferred
                .iter()
                .filter(|key| key.as_str() != "android-latin")
                .cloned(),
        );
    let existing = defs.families.entry(FontFamily::Proportional).or_default();
    preferred.append(existing);
    *existing = preferred;
    ctx.set_fonts(defs);
}
