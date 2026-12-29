//! 使用已授权的原件槽，只读加载骨架和动捕。离开选择、切换来源或导入成功即释放预览。
use super::{
    draw::Gpu,
    effects::Batch,
    math::Mat4,
    mesh::Mesh,
    scene::{DrawObject, Scene, Shape},
    skinning::{
        SkinInstance,
        limb_ends::{self, Ends},
    },
};
use crate::asset3d::skin::Performance;
use eframe::{
    egui,
    egui_wgpu::{RenderState, wgpu},
};
use std::{
    io::Read,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};

type Result<T> = std::result::Result<T, &'static str>;
const SIZE: [u32; 2] = [512, 270];
struct Actor {
    animation: Performance,
    ends: Option<Ends>,
    scene: Scene,
}
impl Actor {
    fn load(paths: &[PathBuf]) -> Result<Self> {
        let mut obj = None;
        let mut bvh = None;
        for path in paths {
            let dest = match extension(path).as_str() {
                "obj" => &mut obj,
                "bvh" => &mut bvh,
                _ => return Err("RIG_SOURCE"),
            };
            if dest.is_some() {
                return Err("RIG_DUPLICATE");
            }
            let n = if extension(path) == "bvh" {
                16 << 20
            } else {
                32 << 20
            };
            let f = crate::core_host::open_selected_file(path).map_err(|_| "RIG_FILE")?;
            if f.metadata().map_err(|_| "RIG_FILE")?.len() > n {
                return Err("RIG_LIMIT");
            }
            let mut text = String::new();
            f.take(n + 1)
                .read_to_string(&mut text)
                .map_err(|_| "RIG_FORMAT")?;
            if text.len() as u64 > n {
                return Err("RIG_LIMIT");
            }
            *dest = Some(text);
        }
        let animation = Performance::import(obj.as_deref(), bvh.as_deref())?;
        if obj.is_none() {
            return Ok(Self {
                animation,
                ends: None,
                scene: super::fps::preview_body(),
            });
        }
        Self::build(animation)
    }
    fn build(mut animation: Performance) -> Result<Self> {
        let rig = &mut animation.rig;
        let ends = Ends::fit(rig).ok_or("RIG_HAND")?;
        let vertices = std::mem::take(&mut rig.vertices);
        let mesh = Mesh {
            positions: vertices.iter().map(|x| x.position).collect(),
            normals: vertices.iter().map(|x| x.normal).collect(),
            indices: std::mem::take(&mut rig.indices),
        };
        let inf = vertices.iter().map(|v| ends.influence(v)).collect();
        let skin =
            SkinInstance::bind(mesh, inf, (0..limb_ends::COUNT).collect()).ok_or("RIG_BIND")?;
        let mut scene = Scene::default();
        scene.objects.push(DrawObject {
            id: String::new(),
            name: String::new(),
            kind: "sentinel-human".into(),
            world: Mat4::IDENTITY,
            shape: Shape::Skinned {
                skin: Box::new(skin),
            },
            color: [0.33, 0.68, 0.91],
            pickable: false,
        });
        Ok(Self {
            animation,
            scene,
            ends: Some(ends),
        })
    }
    fn render(
        &mut self,
        gpu: &mut Gpu,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        t: f32,
    ) -> Result<()> {
        let (pose, tips) = self
            .animation
            .sample(t.rem_euclid(self.animation.duration()))?;
        if self.scene.objects.len() != 1 {
            if !super::fps::preview_motion(&mut self.scene, &pose, tips, (t * 60.) as u64) {
                return Err("RIG_TRANSFORM");
            }
        } else {
            let Shape::Skinned { skin } = &mut self.scene.objects[0].shape else {
                return Err("RIG_BIND");
            };
            let ends = self.ends.as_ref().ok_or("RIG_BIND")?;
            if !skin.update(|j| {
                if j < 11 {
                    return Mat4(pose[j]);
                }
                let i = j - 11;
                limb_ends::rotate_tip(Mat4(pose[limb_ends::PARENT[i]]), ends.pivot[i], tips[i])
            }) {
                return Err("RIG_TRANSFORM");
            }
        }
        let eye = [1.5, 1.1, 3.];
        let view = Mat4::look_at(eye, [0., 0.90, 0.], [0., 1., 0.]).ok_or("RIG_CAMERA")?;
        let vp = Mat4::orthographic(3.98, 2.10, 0.02, 15.).ok_or("RIG_CAMERA")? * view;
        if gpu.render(
            device,
            queue,
            &self.scene,
            &[],
            &[],
            &[],
            1.,
            &vp,
            eye,
            self.scene.objects.len() as u64,
            Some(&Batch::default()),
        ) != (self.scene.objects.len(), false)
        {
            return Err("RIG_DRAW");
        }
        Ok(())
    }
}
fn extension(p: &std::path::Path) -> String {
    p.extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

// 重新选择不能叠加多个高精度模型解析任务，线程创建失败或异常退出时也须归还许可。
static DECODING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
struct DecodePermit;
impl Drop for DecodePermit {
    fn drop(&mut self) {
        DECODING.store(false, std::sync::atomic::Ordering::Release);
    }
}
struct Target {
    gpu: Gpu,
    state: RenderState,
    id: egui::TextureId,
}
impl Drop for Target {
    fn drop(&mut self) {
        self.state.renderer.write().free_texture(&self.id);
    }
}
#[derive(Default)]
pub(crate) struct Preview {
    loading: Option<Receiver<Result<Actor>>>,
    actor: Option<Actor>,
    target: Option<Target>,
    start: Option<Instant>,
    error: Option<&'static str>,
    attempted: bool,
}
impl Preview {
    pub fn texture(&self) -> Option<egui::TextureId> {
        self.target.as_ref().map(|t| t.id)
    }
    pub fn update(
        &mut self,
        ui: &egui::Ui,
        state: Option<&RenderState>,
        files: &[PathBuf],
    ) -> Result<bool> {
        if files.is_empty()
            || files.len() > 2
            || files
                .iter()
                .any(|p| !matches!(extension(p).as_str(), "obj" | "bvh"))
        {
            return Ok(true);
        }
        if let Some(err) = self.error {
            return Err(err);
        }
        let Some(state) = state else { return Ok(true) };
        if !self.attempted {
            if DECODING.swap(true, std::sync::atomic::Ordering::Acquire) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
                return Ok(false);
            }
            let permit = DecodePermit;
            let paths = files.to_vec();
            let (tx, rx) = mpsc::sync_channel(1);
            // 同时只做一次有界解析。回执只发回本选择的接收端，不能覆盖后来的文件。
            std::thread::Builder::new()
                .name("actor-import".into())
                .spawn(move || {
                    let _permit = permit;
                    let _ = tx.send(Actor::load(&paths));
                })
                .map_err(|_| "RIG_WORKER")?;
            self.loading = Some(rx);
            self.attempted = true;
        }
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(actor)) => {
                    self.actor = Some(actor);
                    self.loading = None;
                    self.start = Some(Instant::now());
                }
                Ok(Err(err)) => {
                    self.error = Some(err);
                    return Err(err);
                }
                Err(TryRecvError::Disconnected) => {
                    self.error = Some("RIG_WORKER");
                    return Err("RIG_WORKER");
                }
                Err(TryRecvError::Empty) => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(50));
                    return Ok(false);
                }
            }
        }
        let Some(actor) = &mut self.actor else {
            return Ok(true);
        };
        if self.target.is_none() {
            let mut gpu = Gpu::new(&state.device, SIZE).map_err(|_| "RIG_GPU")?;
            let id = gpu
                .attach(&state.device, &state.renderer)
                .map_err(|_| "RIG_GPU")?;
            self.target = Some(Target {
                gpu,
                state: state.clone(),
                id,
            });
        }
        let target = self.target.as_mut().ok_or("RIG_GPU")?;
        actor.render(
            &mut target.gpu,
            &state.device,
            &state.queue,
            self.start.ok_or("RIG_CLOCK")?.elapsed().as_secs_f32(),
        )?;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "0861 外部动作原件和 GPU"]
    fn real_mocap_pixels() {
        let paths = [std::env::temp_dir().join("walk.bvh")];
        let mut actor = Actor::load(&paths).unwrap();
        let (_instance, device, queue) = super::super::draw::tests::headless_device().unwrap();
        let mut gpu = Gpu::new(&device, SIZE).unwrap();
        // 同一动捕在未绑定的高密度网格和内置角色上都须产生可见运动。
        let obj = crate::asset3d::skin::rig_fixture();
        let source = std::fs::read_to_string(&paths[0]).unwrap();
        let mut fitted =
            Actor::build(Performance::import(Some(&obj), Some(&source)).unwrap()).unwrap();
        fitted.render(&mut gpu, &device, &queue, 0.1).unwrap();
        let a = super::super::draw::tests::read_pixels(&device, &queue, &gpu);
        fitted.render(&mut gpu, &device, &queue, 0.7).unwrap();
        let b = super::super::draw::tests::read_pixels(&device, &queue, &gpu);
        let changed = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
        eprintln!("fitted mocap changed={changed}");
        assert!(changed > 500);
        let mut original = vec![];
        let mut out = (std::env::var_os("GG_ACTOR_CAPTURE").is_some())
            .then(|| std::fs::File::create_new(std::env::temp_dir().join("mocap.raw")).unwrap());
        for f in 0..85 {
            if out.is_none() && !matches!(f, 0 | 10 | 25 | 64 | 83) {
                continue;
            }
            actor
                .render(&mut gpu, &device, &queue, 0.015 + f as f32 / 30.)
                .unwrap();
            let pixels = super::super::draw::tests::read_pixels(&device, &queue, &gpu);
            if let Some(file) = &mut out {
                use std::io::Write;
                file.write_all(&pixels).unwrap();
            }
            if f == 0 {
                original = pixels;
            } else if f == 25 {
                let differences = pixels.iter().zip(&original).filter(|(a, b)| a != b).count();
                eprintln!("mocap changed={differences}");
                assert!(differences > 500);
            }
        }
    }
}
