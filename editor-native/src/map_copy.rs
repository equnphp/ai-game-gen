// 地图文案随程序内嵌，语言选择沿用已有本机配置。
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    sync::OnceLock,
};

const LOCALES: [&str; 7] = ["en", "zh-Hans", "zh-Hant", "ja", "ko", "es", "fr"];
const PROFILE_LIMIT: u64 = 8192;
type Strings = BTreeMap<String, [String; LOCALES.len()]>;
static STRINGS: OnceLock<Strings> = OnceLock::new();
static REVIEW: OnceLock<Strings> = OnceLock::new();
static ASSETS: OnceLock<Strings> = OnceLock::new();
static SHELL: OnceLock<Strings> = OnceLock::new();
static EXPORTS: OnceLock<Strings> = OnceLock::new();
static GRAPHS: OnceLock<Strings> = OnceLock::new();
static PROJECT_MODES: OnceLock<Strings> = OnceLock::new();
static CHAT: OnceLock<Strings> = OnceLock::new();
static WORKSPACE: OnceLock<Strings> = OnceLock::new();
static SCENE: OnceLock<Strings> = OnceLock::new();
static SCENE_UI: OnceLock<Strings> = OnceLock::new();
static WORKFLOW: OnceLock<Strings> = OnceLock::new();
static WORKFLOW_UI: OnceLock<Strings> = OnceLock::new();
static CAPTURE: OnceLock<Strings> = OnceLock::new();
static PUBLISH: OnceLock<Strings> = OnceLock::new();
static PUBLISH_UI: OnceLock<Strings> = OnceLock::new();
static CLIP: OnceLock<Strings> = OnceLock::new();
static CLIP_UI: OnceLock<Strings> = OnceLock::new();
static TUNING: OnceLock<Strings> = OnceLock::new();
static IMPORTS: OnceLock<Strings> = OnceLock::new();
static EVIDENCE: OnceLock<Strings> = OnceLock::new();
static TEMPLATES: OnceLock<Strings> = OnceLock::new();
static TEMPLATES_UI: OnceLock<Strings> = OnceLock::new();
static STATES: OnceLock<Strings> = OnceLock::new();
pub const LANGUAGES: [&str; 7] = [
    "English",
    "简体中文",
    "繁體中文",
    "日本語",
    "한국어",
    "Español",
    "Français",
];

#[derive(Clone, Copy)]
pub struct Copy {
    locale: usize,
}

impl Copy {
    pub fn for_projects(projects: &Path) -> Self {
        let locale = projects
            .parent()
            .and_then(|root| load_locale(&root.join("editor-profile/editor-locale-v1.json")))
            .unwrap_or(0);
        Self { locale }
    }

    // 文案表是编译期嵌入的静态数据，返回值的生命周期不依赖调用方持有的副本。
    pub fn t(&self, key: &str) -> &'static str {
        let strings = STRINGS.get_or_init(|| {
            serde_json::from_str(include_str!("map_locales/copy.json"))
                .expect("embedded map copy must be valid JSON")
        });
        let review = REVIEW.get_or_init(|| {
            serde_json::from_str(include_str!("map_locales/review.json"))
                .expect("embedded review copy must be valid JSON")
        });
        review
            .get(key)
            .or_else(|| strings.get(key))
            .or_else(|| {
                PROJECT_MODES
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/project_modes.json"))
                            .expect("embedded project mode copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                CHAT
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/chat.json"))
                            .expect("embedded chat copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                SCENE_UI
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/scene_ui.json"))
                            .expect("embedded scene ui copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                WORKFLOW
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/workflow.json"))
                            .expect("embedded workflow copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                WORKFLOW_UI
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/workflow_ui.json"))
                            .expect("embedded workflow ui copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                CAPTURE
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/capture.json"))
                            .expect("embedded capture copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                PUBLISH
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/publish.json"))
                            .expect("embedded publish copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                PUBLISH_UI
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/publish_ui.json"))
                            .expect("embedded publish ui copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                CLIP
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/clip.json"))
                            .expect("embedded clip copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                CLIP_UI
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/clip_ui.json"))
                            .expect("embedded clip ui copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                TUNING
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/tuning.json"))
                            .expect("embedded tuning copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                IMPORTS
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/imports.json"))
                            .expect("embedded imports copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                EVIDENCE
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/evidence.json"))
                            .expect("embedded evidence copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                TEMPLATES
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/templates.json"))
                            .expect("embedded templates copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                TEMPLATES_UI
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/templates_ui.json"))
                            .expect("embedded templates ui copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                STATES
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/states.json"))
                            .expect("embedded state board copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                SCENE
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/scene.json"))
                            .expect("embedded scene copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                WORKSPACE
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/workspace.json"))
                            .expect("embedded workspace copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                ASSETS
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/assets.json"))
                            .expect("embedded asset copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                GRAPHS
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/graphs.json"))
                            .expect("embedded graph copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                EXPORTS
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/exports.json"))
                            .expect("embedded export copy")
                    })
                    .get(key)
            })
            .or_else(|| {
                SHELL
                    .get_or_init(|| {
                        serde_json::from_str(include_str!("map_locales/shell.json"))
                            .expect("embedded shell copy")
                    })
                    .get(key)
            })
            .map_or("", |row| row[self.locale].as_str())
    }

    pub fn locale(&self) -> usize {
        self.locale
    }

    // 独立玩家从关卡取已校验的语言索引，复用试玩界面文案，不读取编辑器偏好。
    #[cfg(gg_android_fps)]
    pub(crate) fn for_player(locale: usize) -> Self {
        Self { locale: if locale < LANGUAGES.len() { locale } else { 0 } }
    }

    // 基础自测直接指定语言，不读取用户本机的语言配置。
    #[cfg(test)]
    pub(crate) fn for_test(locale: usize) -> Self {
        Self { locale }
    }

    pub fn select(&mut self, locale: usize, projects: &Path) -> Result<(), String> {
        let root = projects
            .parent()
            .ok_or("无法定位本机语言配置")?
            .join("editor-profile");
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let target = root.join("editor-locale-v1.json");
        if fs::symlink_metadata(&target).is_ok_and(|entry| !entry.is_file()) {
            return Err("语言配置路径不可写".into());
        }
        let mut value = serde_json::json!({"schemaVersion":1,"locale":LOCALES[locale]});
        let checksum = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&value).map_err(|e| e.to_string())?)
        );
        value["checksum"] = Value::String(checksum);
        let temp = root.join(format!(".language-{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| -> Result<(), String> {
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp)
                .map_err(|e| e.to_string())?;
            file.write_all(&serde_json::to_vec(&value).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            drop(file);
            fs::rename(&temp, &target).map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result?;
        self.locale = locale;
        Ok(())
    }
}

// 沿用 v1 去除 checksum 后的紧凑 JSON 摘要；配置无效时回退到英文。
fn load_locale(path: &Path) -> Option<usize> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > PROFILE_LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(PROFILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > PROFILE_LIMIT {
        return None;
    }
    let mut value: Value = serde_json::from_slice(&bytes).ok()?;
    if value["schemaVersion"] != 1 {
        return None;
    }
    let checksum = value.as_object_mut()?.remove("checksum")?;
    let payload = serde_json::to_vec(&value).ok()?;
    if checksum.as_str()? != format!("{:x}", Sha256::digest(&payload)) {
        return None;
    }
    let locale = value["locale"].as_str()?;
    LOCALES.iter().position(|supported| *supported == locale)
}
