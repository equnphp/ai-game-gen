//! UI 离屏验证只用独立内存数据，不连接宿主、模型或任何用户工程。
use super::*;
use crate::window::{Editor, apply_theme};
use eframe::egui_wgpu::{self, wgpu};
use std::path::PathBuf;

fn settle<F: std::future::Future>(instance: &wgpu::Instance, f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    for _ in 0..200 {
        if let std::task::Poll::Ready(r) = f.as_mut().poll(&mut cx) {
            return r;
        }
        instance.poll_all(true);
    }
    panic!("等待设备超时")
}

fn pending_plan(project: Uuid, conversation: Uuid) -> crate::project_dialogue::pair::Plan {
    use crate::project_dialogue::pair;
    serde_json::from_value(serde_json::json!({
        "project": project, "conversation": conversation, "version": 4,
        "offer": {"schema": "gg-project-dialogue-pair/1", "offerId": Uuid::new_v4(),
            "challenge": Uuid::new_v4(), "peerId": Uuid::new_v4(), "model": pair::MODEL,
            "taskHash": pair::hash(&serde_json::json!({"fixture":"task"})),
            "replySchemaHash": pair::hash(&serde_json::json!({"fixture":"reply"})),
            "expiresAtUnixMs": crate::job_store::now() + 60_000},
        "request": Uuid::new_v4(), "call": Uuid::new_v4(), "previous": null,
        "first": true, "answering": false, "included": true, "earlier": false,
        "wire": {}, "basis": {}, "plan": {}, "grant": Uuid::new_v4()
    })).unwrap()
}

#[test]
fn input_stays_with_its_project() {
    let mut phone = Phone::default();
    phone.received(true, Some("a"));
    phone.input = "保留巡逻路线".into();
    phone.received(true, None);
    phone.received(true, Some("b"));
    assert!(phone.input.is_empty());
    phone.received(true, Some("a"));
    assert_eq!(phone.input, "保留巡逻路线");
}
#[test]
fn dismiss_first_confirmation_keeps_input() {
    let mut phone = Phone {
        first: "第一句".into(),
        creating: true,
        composing: true,
        ..Phone::default()
    };
    phone.received(true, Some("abc"));
    assert_eq!(phone.pending_text.as_deref(), Some("第一句"));
    assert!(phone.back());
    assert_eq!(phone.input, "第一句");
    assert!(phone.pending_text.is_none());
    assert!(!phone.back());
}
#[test]
fn all_menu_labels_exist() {
    for locale in 0..7 {
        let c = CopyBook::for_test(locale);
        for p in [
            Place::Scene,
            Place::Workflow,
            Place::Imports,
            Place::Templates,
            Place::Publish,
        ] {
            assert!(!crate::shell::text(c, &format!("shell.nav.{}", p.id())).is_empty());
        }
    }
}
#[test]
#[ignore = "仅在授权的 Android 设备上进行无窗口渲染"]
fn render_dialogue() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = settle(
        &instance,
        instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
    )
    .unwrap();
    let (device, queue) = settle(&instance, adapter.request_device(&Default::default())).unwrap();
    let ctx = egui::Context::default();
    let copy = CopyBook::for_test(1);
    ctx.set_theme(egui::Theme::Light);
    apply_theme(&ctx, copy);
    let mut app = Editor::unconnected(
        &ctx,
        None,
        copy,
        PathBuf::new(),
        std::sync::mpsc::channel().1,
    );
    app.available = true;
    app.view.projects = ["砂城暗影", "云端车站", "岛屿手记", "夜航计划"]
        .into_iter()
        .enumerate()
        .map(|(i, title)| crate::project::ProjectCard {
            directory: i.to_string(),
            project_id: Some(i.to_string()),
            title: title.to_string(),
            revision: Some(["0", "5", "3", "8"][i].into()),
            issue: None,
            modified: Some(
                std::time::SystemTime::now() - std::time::Duration::from_secs(i as u64 * 43200),
            ),
        })
        .collect();
    app.phone
        .drafts
        .insert("0".into(), "敌人发现你以后，该怎么行动？".into());
    app.phone
        .drafts
        .insert("1".into(), "把第二关的入口挪到左侧".into());
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = egui_wgpu::Renderer::new(&device, format, Default::default());
    for number in 1..=23 {
        let (width, height) = if matches!(number, 19..=23) {
            (1688, 780)
        } else {
            (780, 1688)
        };
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let surface = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = surface.create_view(&Default::default());
        app.phone.composing = (2..=18).contains(&number);
        app.phone.creating = number == 3;
        app.phone.creating_local = matches!(number, 2 | 3);
        app.view.name = "砂城暗影".into();
        app.view.head = "4".into();
        app.chat_messages.clear();
        app.phone.first =
            "做一个横屏 3D FPS《砂城暗影》，先有一个能玩的训练关，敌人会巡逻和追击。".into();
        app.phone.sheet = match number {
            4 | 19 => Sheet::Question,
            5 | 14 | 21 => Sheet::Answer,
            6 | 16 | 20 => Sheet::Plan,
            8 | 15 => Sheet::Detail,
            10 | 12 | 18 => Sheet::Deliverables,
            11 | 23 => Sheet::Privacy,
            13 => Sheet::Confirm,
            17 | 22 => Sheet::History,
            _ => Sheet::None,
        };
        app.phone.pending_text = matches!(number, 5 | 11 | 13 | 23)
            .then(|| app.phone.first.clone());
        if number >= 6 {
            use crate::chat_panel::{ChatMessage, Speaker};
            app.chat_messages = vec![
                ChatMessage {
                    speaker: Speaker::User,
                    text: "调查速度慢一点".into(),
                },
                ChatMessage {
                    speaker: Speaker::Assistant,
                    text:
                        "我会调慢第 2 个敌人前去调查枪声的速度。你手调的巡逻路线和追击规则都保留。"
                            .into(),
                },
            ];
        }
        if number >= 5 {
            use crate::project_dialogue::{Item, Record, pair};
            use serde_json::json;
            let project = Uuid::new_v4();
            let conversation = Uuid::new_v4();
            let request = Uuid::new_v4();
            let q = if matches!(number, 4 | 5 | 9 | 10 | 14 | 15 | 19) {
                json!({"schema":"gg-project-dialogue-reply/1","kind":"clarification",
                "text":"训练关的基本设置已经定好。敌人什么时候开始追击，需要你来定。",
                "questions":[{"key":"q","prompt":"敌人发现玩家后，该怎么行动？","reason":"确认警戒行为",
                    "impact":"影响追击时机","required":true,"allowFree":true,
                    "choices":[{"key":"a","label":"立即追击"},{"key":"b","label":"先警戒，再追击"}],
                    "suggestedChoice":"b","blockedStages":[]} ]})
            } else {
                json!({"schema":"gg-project-dialogue-reply/1","kind":"plan",
                "text":"保留手调巡逻路线，敌人先警戒再追击，换枪后继续核对原任务。",
                "stages":[{"key":"s","title":"调整警戒与路线","summary":"保留手调路线，敌人发现玩家后先警告再追击。","dependsOn":[]},
                    {"key":"t","title":"核对并试玩","summary":"采用后继续对话，断网只查原任务，不重复执行。","dependsOn":["s"]}]})
            };
            let record = Record {
                request,
                session: conversation,
                hash: pair::hash(&q),
                user: app.phone.first.clone(),
                answer: pair::visible(&q),
                delivery: Some(q.clone()),
                context: vec![],
                decision: matches!(number, 7 | 9 | 16 | 18 | 20 | 22),
            };
            let mut pair = pair::State::default();
            pair.last = Some(q.clone());
            pair.last_id = Some(request);
            pair.answers = vec!["先举枪警告，继续开火才追击。".into()];
            pair.pending = if matches!(number, 6 | 20) {
                Some(pending_plan(project, conversation))
            } else {
                None
            };
            pair.earlier = if number == 22 { Some(Vec::new()) } else { None };
            pair.closed_unknown = matches!(number, 13 | 15 | 22);
            pair.failed = if number == 8 {
                Some("OPENCODE_HTTP_IO".into())
            } else {
                None
            };
            app.phone.storage = Some(Client::for_render(Item {
                project,
                conversation,
                name: "砂城暗影".into(),
                shell: true,
                version: 4,
                modified: 0,
                draft: String::new(),
                first: record.user.clone(),
                queue: vec![],
                recent: vec![record],
                pair,
            }));
            app.phone.select_local(project);
            app.phone.pair.answers = vec!["先举枪警告，继续开火才追击。".into()];
            app.phone.pair.answer_id = Some(request);
            app.phone.pair.dirty = matches!(number, 5 | 14 | 21);
            app.phone.pair.details = matches!(number, 17 | 22);
            app.phone.pair.error = if matches!(number, 8 | 22) { Some(43) } else { None };
            app.phone.local_project = Some(project);
            if number == 9 {
                app.phone.sheet = Sheet::Answer;
            }
        }
        for frame in 0..4 {
            let mut raw = egui::RawInput {
                screen_rect: Some(rect(0., 0., width as f32 / 2., height as f32 / 2.)),
                time: Some(number as f64 + frame as f64 * 0.14),
                ..Default::default()
            };
            raw.viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(2.);
            let out = ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|ui| {
                    if number >= 5 {
                        app.phone_local(ui)
                    } else if number < 5 {
                        app.phone_projects(ui)
                    } else {
                        app.phone_conversation(ui)
                    }
                });
            });
            for (id, delta) in &out.textures_delta.set {
                for change in delta {
                    renderer.update_texture(&device, &queue, *id, change);
                }
            }
            if frame != 3 {
                continue;
            }
            let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
            let info = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [width, height],
                pixels_per_point: out.pixels_per_point,
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            let cmds = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &info);
            {
                let mut pass = encoder
                    .begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    })
                    .forget_lifetime();
                renderer.render(&mut pass, &jobs, &info);
            }
            let stride = (width * 4).div_ceil(256) * 256;
            let read = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (stride * height) as u64,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                surface.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: Some(height),
                    },
                },
                size,
            );
            queue.submit(cmds.into_iter().chain([encoder.finish()]));
            let slice = read.slice(..);
            slice.map_async(wgpu::MapMode::Read, |result| result.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let rgba: Vec<u8> = mapped
                .chunks_exact(stride as usize)
                .flat_map(|s| s[..width as usize * 4].iter().copied())
                .collect();
            // 隐私说明只有正文与白色底板，按页面核验，不能要求所有底板都有主操作。
            let count = |rgba8: [u8; 4]| rgba.chunks_exact(4).filter(|s| *s == rgba8).count();
            assert!(
                count(WHITE.to_array()) > 5000 && count(INK.to_array()) > 10,
                "page {number}"
            );
            if matches!(number, 1..=3 | 6 | 7 | 11 | 20) {
                assert!(count(BLUE.to_array()) > 200, "blue action {number}");
            }
            if matches!(number, 3..=5 | 8 | 11 | 13 | 15 | 19 | 23) {
                assert!(count(BG.to_array()) < 2000, "no modal mask {number}");
            }
            if number == 5 {
                // 无配对的确认页必须显示禁用色或正常操作区，不能被上一个弹层裁掉。
                assert!(
                    rgba.chunks_exact(4)
                        .skip((height as usize - 145) * width as usize)
                        .any(|p| p == OFF.to_array()),
                    "confirmation footer"
                );
            }
            if let Some(path) = std::env::var_os("GG_UI_CAPTURE_DIR") {
                std::fs::create_dir_all(&path).unwrap();
                std::fs::write(
                    PathBuf::from(path).join(format!("dialogue-{number}.rgba")),
                    rgba,
                )
                .unwrap();
            }
        }
    }
}

#[test]
fn first_creation_is_scoped_to_the_saved_draft() {
    use crate::project_dialogue::{Command, Index, NewDraft};
    let draft = Uuid::new_v4();
    let index = Index {
        first: Some(NewDraft {
            id: draft,
            rev: 7,
            text: "首句".into(),
        }),
        ..Default::default()
    };
    let create = |id| {
        Command::new(
            &index,
            None,
            Change::Create {
                draft: id,
                title: "测试".into(),
            },
        )
    };
    assert!(create(Uuid::new_v4()).is_err());
    let command = create(draft).unwrap();
    assert_eq!(command.version, 7);
    assert_ne!(command.project.unwrap(), command.conversation.unwrap());
    assert!(
        Command::new(
            &index,
            command.project,
            Change::Next("不得跳过首次提交".into())
        )
        .is_err()
    );
}

#[test]
fn project_switch_resets_pending_input_origin() {
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let mut phone = Phone::default();
    phone.received(true, Some(&a.to_string()));
    phone.input = "下一轮".into();
    phone.edited = Some(a);
    phone.received(true, Some(&b.to_string()));
    assert!(phone.edited.is_none() && phone.input.is_empty());
    phone.received(true, Some(&a.to_string()));
    assert_eq!(phone.input, "下一轮");
}

#[test]
fn history_cursor_keeps_its_project_and_ceiling() {
    use crate::project_dialogue::{
        Item,
        history::{Page, Query, SIZE},
    };
    let mut item = Item {
        project: Uuid::new_v4(),
        conversation: Uuid::new_v4(),
        name: String::new(),
        shell: false,
        version: 201,
        modified: 0,
        draft: String::new(),
        first: String::new(),
        queue: vec![],
        recent: vec![],
        pair: Default::default(),
    };
    let mut page = Page {
        key: Query::latest(&item),
        records: vec![],
        older: true,
    };
    assert!(page.adjacent(false).is_none());
    item.version += 10;
    for n in 1..=6 {
        page.key = page.adjacent(true).unwrap();
        assert_eq!(page.key.offset, n * SIZE);
        assert_eq!(page.key.ceiling, 201);
        assert!(page.key.matches(&item));
    }
    page.older = false;
    assert!(page.adjacent(true).is_none());
    assert_eq!(page.adjacent(false).unwrap().offset, 150);
    item.version = 200;
    assert!(!page.key.matches(&item));
    item.version = 211;
    item.conversation = Uuid::new_v4();
    assert!(!page.key.matches(&item));
    item.conversation = page.key.conversation;
    item.project = Uuid::new_v4();
    assert!(!page.key.matches(&item));
}
