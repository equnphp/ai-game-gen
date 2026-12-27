//! 同一工程的已登记 GLB。工程线程读取一次，渲染线程只使用已验证的不可变网格。
use super::{Event, Kind, Model, V, add, motion::Pose, rotate};
use crate::viewport::SharedPart;
#[cfg(target_os = "android")]
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default, Clone)]
pub(crate) struct Assets {
    pub loaded: BTreeMap<String, Arc<Prepared>>,
    pub failures: BTreeMap<String, String>,
    pub key: String,
}

pub(crate) struct Prepared {
    pub model: Model,
    pub parts: Vec<SharedPart>,
}
impl Prepared {
    pub fn new(model: Model) -> Self {
        // 原件使用单位起始旋转、原中心为首帧。上传一次，之后只变换各部件的世界矩阵。
        let parts = model
            .scene_parts(0.)
            .into_iter()
            .map(SharedPart::from)
            .collect();
        Self { model, parts }
    }
    pub fn basis(&self, i: usize, t: f32) -> [V; 4] {
        let p = Pose::new(&self.model, i, t);
        [
            p.vector([1., 0., 0.]),
            p.vector([0., 1., 0.]),
            p.vector([0., 0., 1.]),
            p.point([0.; 3]),
        ]
    }
    pub fn samples(
        &self,
        t: f32,
        mut light: impl FnMut(usize, V, V, f32),
        mut particle: impl FnMut(V, V, f32, f32, bool),
    ) {
        for &Event(kind, i, power) in &self.model.recipe.fx {
            if !matches!(kind, Kind::Light | Kind::Sparks | Kind::Mist) {
                continue;
            }
            let form = &self.model.recipe.parts[i];
            let pose = Pose::new(&self.model, i, t);
            let anchor = pose.point(add(
                form.center(),
                rotate([0., form.size()[1] * 0.5, 0.], form.angles()),
            ));
            let color = self.parts[i].color;
            let size = form.size().into_iter().fold(0., f32::max);
            if kind == Kind::Light {
                light(i, anchor, color, power as f32 * size * size * 0.84);
                continue;
            }
            let mist = kind == Kind::Mist;
            for p in super::particles::sample(mist, power, t, i as u32, size) {
                if p.energy > 0. {
                    particle(
                        add(anchor, pose.vector(rotate(p.position, form.angles()))),
                        color,
                        p.radius,
                        p.energy,
                        mist,
                    );
                }
            }
        }
    }
    pub fn material_tag(&self, i: usize) -> f32 {
        if self.parts[i].emission.iter().any(|v| *v > 0.) {
            4.
        } else if self.model.parts[i].material.metallic > 0.5 {
            3.
        } else {
            2.
        }
    }
}

impl Assets {
    pub fn animated(&self) -> bool {
        self.loaded
            .values()
            .any(|p| p.model.tracks() > 0 || p.model.emitters() > 0)
    }
    #[cfg(target_os = "android")]
    pub fn reload(
        &mut self,
        host: &mut crate::core_host::CoreHost,
        project: &str,
        head: &str,
        doc: Option<&Value>,
    ) {
        use super::{
            library::Entry,
            reference::{Relation, relation},
        };
        let Some(d) = doc.filter(|d| d["kind"] == "scene3d") else {
            *self = Self::default();
            return;
        };
        let key = format!(
            "{project}/{head}/{}/{}/{}",
            d["documentId"], d["versionId"], d["contentHash"]
        );
        if self.key == key && self.failures.is_empty() {
            return;
        }
        *self = Self {
            key,
            ..Default::default()
        };
        let body = &d["body"];
        let mut bytes = 0usize;
        let mut triangles = 0usize;
        let ids: std::collections::BTreeSet<_> = body["objects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o["kind"] == "model")
            .filter_map(|o| o["model"]["resourceId"].as_str())
            .collect();
        for (index, id) in ids.into_iter().enumerate() {
            // 限制读取次数、解码体积和网格预算。超限只影响显示，绝不改写或解绑文档。
            let mut load = || -> Result<Prepared, String> {
                if index >= 16 {
                    return Err("VIEWPORT_MODEL_BUDGET".into());
                }
                let row = crate::request(
                    host,
                    "asset.read",
                    Some(project),
                    None,
                    serde_json::json!({"assetId":id}),
                )?;
                let entry = Entry::parse(&row).ok_or("VIEWPORT_MODEL_UNSUPPORTED")?;
                if row["assetId"] != id || relation(body, &row) != Relation::Registered {
                    return Err("VIEWPORT_RESOURCE_MISMATCH".into());
                }
                let count = row["metadata"]["model"]["triangles"]
                    .as_u64()
                    .ok_or("VIEWPORT_RESOURCE_MISMATCH")?;
                if bytes + entry.size > 16 * 1024 * 1024
                    || count > 192000
                    || triangles + count as usize > 192000
                {
                    return Err("VIEWPORT_MODEL_BUDGET".into());
                }
                let m = entry.load(head, &row, |hash, size| host.model_blob(hash, size))?;
                bytes += entry.size;
                triangles += m.triangles;
                Ok(Prepared::new(m))
            };
            match load() {
                Ok(model) => {
                    self.loaded.insert(id.to_owned(), Arc::new(model));
                }
                Err(e) => {
                    self.failures.insert(id.to_owned(), e);
                }
            }
        }
    }
}
