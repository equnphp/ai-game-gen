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
    }))
    .unwrap()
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
    render_pages(1..=23);
}

#[test]
#[ignore = "授权的 Android 设备 GPU 回读，使用临时试玩簿，不写正式项目"]
fn render_gameplay_bindings() {
    render_pages(24..=29);
    render_pages(34..=47);
}

#[test]
#[ignore = "授权的 Android GPU 窄屏编辑面板回读，不写用户项目"]
fn render_binding_editor() {
    render_pages(30..=33);
}

fn render_pages(pages: std::ops::RangeInclusive<usize>) {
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
    let mut failures = Vec::new();
    for number in pages {
        let gameplay = number >= 24;
        // 各采集两款真实模板的竖屏试玩、数据面板和横屏试玩。
        let mut demo = gameplay.then(|| playroom::hud_capture(number));
        // 以 320 逻辑点的窄栏宽度渲染整个可滚动面板，不把长图当作手机物理屏幕。
        let (width, height) = if matches!(number, 34 | 35 | 40..=43 | 46) {
            (640, 1380)
        } else if matches!(number, 36 | 37) {
            (720, 1560)
        } else if matches!(number, 38 | 39 | 44 | 45 | 47) {
            (1688, 780)
        } else if number >= 30 {
            (640, 5800)
        } else if matches!(number, 19..=23 | 28..=29) {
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
        app.phone.creating = false;
        app.phone.creating_local = false;
        app.view.name = "砂城暗影".into();
        app.view.head = "4".into();
        app.chat_messages.clear();
        app.phone.first =
            "做一个横屏 3D FPS《砂城暗影》，先有一个能玩的训练关，敌人会巡逻和追击。".into();
        app.phone.sheet = match number {
            4 | 13 | 19 => Sheet::Answer,
            6 | 9 | 20 => Sheet::Plan,
            10 | 15 | 17 => Sheet::Detail,
            16 => Sheet::Deliverables,
            11 | 23 => Sheet::Confirm,
            14 | 21 => Sheet::Conflict,
            18 | 22 => Sheet::History,
            _ => Sheet::None,
        };
        app.phone.pending_text =
            matches!(number, 5 | 11 | 13 | 23).then(|| app.phone.first.clone());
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
        if number >= 4 && !gameplay {
            use crate::project_dialogue::{Item, Record, pair};
            use serde_json::json;
            let project = Uuid::new_v4();
            let conversation = Uuid::new_v4();
            let request = Uuid::new_v4();
            let q = if matches!(number, 4 | 5 | 10 | 13 | 14 | 15 | 19) {
                json!({"schema":"gg-project-dialogue-reply/1","kind":"clarification",
                "text":"训练关的基本设置已经定好。敌人什么时候开始追击，需要你来定。",
                "questions":[{"key":"q","prompt":"敌人发现玩家后，该怎么行动？","reason":"确认警戒行为",
                    "impact":"影响追击时机","required":true,"allowFree":true,
                    "choices":[{"key":"a","label":"立即追击"},{"key":"b","label":"先警戒，再追击"}],
                    "suggestedChoice":"b","blockedStages":[]} ]})
            } else if matches!(number, 6 | 20) {
                json!({"schema":"gg-project-dialogue-reply/1","kind":"plan",
                "text":"替换当前武器，用项目里的步枪。保留伤害、后坐力和开火操作。",
                "stages":[{"key":"weapon","title":"替换当前武器","summary":"手枪换为步枪，使用项目资源库中的配套资源。","dependsOn":[]},
                    {"key":"reload","title":"附加换弹动作","summary":"缺少动作片段，保留原动作，仍可换枪。","dependsOn":["weapon"]}]})
            } else if number == 9 {
                json!({"schema":"gg-project-dialogue-reply/1","kind":"plan",
                "text":"调查速度从 3.0 调整为 2.5 米/秒，只改第 2 个敌人。",
                "stages":[{"key":"speed","title":"调查速度","summary":"只改调查速度，巡逻和追击速度不变。","dependsOn":[]}]})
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
            // 与持久层相同，最近页的每条对话都必须有真实轮序。
            pair.completed_turns = 1;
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
            if number == 16 {
                let rows = deliveries::plans(app.pair_item(project).unwrap());
                assert_eq!(rows.len(),1);
                assert!(rows[0].current && rows[0].round == 1 && rows[0].request == request);
            }
            app.phone.composing = (2..=18).contains(&number);
            app.phone.sheet = match number {
                4 | 13 | 19 => Sheet::Answer,
                6 | 9 | 20 => Sheet::Plan,
                10 | 15 | 17 => Sheet::Detail,
                16 => Sheet::Deliverables,
                11 | 23 => Sheet::Confirm,
                14 | 21 => Sheet::Conflict,
                18 | 22 => Sheet::History,
                _ => Sheet::None,
            };
            app.phone.pair.answers = vec!["先举枪警告，继续开火才追击。".into()];
            app.phone.pair.answer_id = Some(request);
            app.phone.pair.dirty = matches!(number, 5 | 14 | 21);
            app.phone.pair.details = matches!(number, 17 | 22);
            app.phone.pair.error = if matches!(number, 8 | 22) {
                Some(43)
            } else {
                None
            };
            app.phone.pair.conflict = matches!(number, 14 | 21).then(|| super::pair_ui::Conflict {
                object: "训练关 / 第 2 个敌人".into(),
                base: "巡逻点 1 → 2 → 3".into(),
                manual: "巡逻点 1 → 3 → 2".into(),
                proposal: "巡逻点 1 → 2 → 4".into(),
            });
            app.phone.local_project = Some(project);
            if matches!(number, 6 | 9 | 20) {
                // 方案面板使用已生成的本机候选，主操作固定在底部；不连接模型或工程。
                app.view.project_id = Some(project.to_string());
                app.view.directory = format!("{project}.ggproject");
                app.view.branch_id = Some("main".into());
                app.view.head = "2".into();
                app.view.range_context = Some(("snap".into(), "manifest".into()));
                app.view.documents = vec![
                    json!({"id":"scene","kind":"scene3d"}),
                    json!({"id":"rules","kind":"scene3d.fps_rules","schemaVersion":2}),
                ];
                app.range_candidate = Some(crate::range_adoption::Candidate {
                    start: Uuid::new_v4(),
                    base: "2".into(),
                    branch: "main".into(),
                    snapshot: "snap".into(),
                    data: json!({"format":"local-fps-flow/1","rules":{
                        "yawCdeg":0,"sceneDocumentId":"scene","targetObjectIds":["target"],
                        "combat":{"weapon":"mp5","recoil":"standard"},
                        "objective":{"fuseSeconds":30,"roundsToWin":2,"plan":"split"}}}),
                });
            }
            if number == 11 {
                // 首次外发前已有配对授权计划，允许本次发送才应可用。
                app.view.project_id = Some(project.to_string());
                app.phone.pair.target = Some((project, false));
                app.phone.pair.grant = Some(pending_plan(project, conversation));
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
            let mut out = ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|ui| {
                    if let Some(draw) = &mut demo {
                        draw(ui)
                    } else if number == 1 {
                        app.phone_projects(ui)
                    } else if number >= 5 {
                        app.phone_local(ui)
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
            // 像素已提交给 GPU；清掉本轮纹理增量，避免测试结束把未应用资源当成渲染泄漏。
            out.textures_delta.clear();
            if frame != 3 {
                continue;
            }
            if (30..=33).contains(&number) {
                let words: Vec<_> = out.shapes.iter().filter_map(|shape| {
                    if let egui::Shape::Text(t) = &shape.shape {
                        Some(t.galley.text())
                    } else { None }
                }).collect();
                let (i, key) = match number {
                    30 => (1,"linkedReading"),
                    31 | 33 => (0,"maxReadings"),
                    _ => (1,"lastReading"),
                };
                let reason = crate::gameplay::hud::copy::tr(i,key);
                assert!(words.iter().any(|s| s.contains(reason)), "未绘制禁用原因 {reason}");
                if matches!(number, 31 | 33) {
                    assert!(words.contains(&"Cooldown left (frames)"));
                    assert!(words.contains(&"Conditions"));
                    // 原始 galley.text 即使截断仍有完整文案，同时检查实际绘制没有省略帧数。
                    let reading = words.iter().find_map(|s| s.strip_prefix("Cooldown (f) ")).unwrap();
                    if number == 31 { assert_eq!(reading, "0"); }
                    else { assert!(reading.parse::<u32>().unwrap() >= 10); }
                    for line in [format!("Cooldown (f) {reading}"), format!("{reading}  =  0")] {
                        assert!(out.shapes.iter().any(|s| matches!(&s.shape,
                            egui::Shape::Text(t) if t.galley.text() == line &&
                                !t.galley.elided && t.galley.rows.len() == 1
                        )), "窄屏必须完整绘制 {line}");
                    }
                }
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
            if let Some(path) = std::env::var_os("GG_UI_CAPTURE_DIR") {
                std::fs::create_dir_all(&path).unwrap();
                std::fs::write(
                    PathBuf::from(path).join(format!("dialogue-{number}.rgba")),
                    &rgba,
                )
                .unwrap();
            }
            // 先保存全部状态再汇总断言，单个页面缺件时仍能完成其余截图和定位。
            let count = |rgba8: [u8; 4]| rgba.chunks_exact(4).filter(|s| *s == rgba8).count();
            if (30..=33).contains(&number) {
                assert!(count(BLUE.to_array()) > 200 && count(INK.to_array()) > 100);
                continue;
            }
            if gameplay {
                // 同时要求本地模板的文字、底色和数据强调色实际进入 GPU 输出。
                let surface = count([16, 38, 59, 255]);
                let accent = count([86, 229, 190, 255]);
                let ink = count([245, 250, 255, 255]);
                eprintln!("gameplay {number} surface={surface} accent={accent} ink={ink}");
                // 防止模板的普通暂停页误禁用横屏分区。两倍像素回读中只计真实场地底色。
                if matches!(number, 29 | 39) {
                    let floor = count([167, 195, 190, 255]);
                    eprintln!("arena {number} floor={floor}");
                    if floor < 30_000 {
                        failures.push(format!("横屏战场过小 {number}"));
                    }
                }
                if surface < 1000 || ink < 10 || accent < 20 {
                    failures.push(format!("gameplay {number}"));
                }
                continue;
            }
            if number == 19 {
                // 横屏回答按钮应完整显示在右栏底部，题目和自由输入在独立滚动区。
                let visible_rows = rgba.chunks_exact(width as usize * 4).rev().take(145)
                    .filter(|row|row[width as usize * 2..].chunks_exact(4).filter(|p| *p == BLUE.to_array()).count() > 155)
                    .count();
                assert!(visible_rows >= 68, "横屏回答按钮被遮挡 {visible_rows}");
            }
            if number == 16 {
                // 当前夹具恰有一个待审方案。末屏应为留白，不能露出对话底部的输入条。
                assert!(count([234,241,255,255])>5000 && count(BLUE.to_array())>200);
                let footer = rgba.chunks_exact(4).skip((height as usize - 120) * width as usize);
                assert!(footer.take(80 * width as usize).all(|p|p==BG.to_array()),"P16 背景透出下层对话");
            }
            if count(WHITE.to_array()) <= 5000 || count(INK.to_array()) <= 10 {
                failures.push(format!("page {number}"));
            }
            if matches!(number, 1..=3 | 6 | 7 | 9 | 11 | 13 | 14 | 19 | 20 | 21)
                && count(BLUE.to_array()) <= 200
            {
                failures.push(format!("blue action {number}"));
            }
            if matches!(number, 4 | 11 | 13 | 14) && count(BG.to_array()) >= 2000 {
                failures.push(format!("no modal mask {number}"));
            }
            if number == 5
                && !rgba
                    .chunks_exact(4)
                    .skip((height as usize - 145) * width as usize)
                    .any(|p| p == OFF.to_array())
            {
                // 无配对的确认页必须显示禁用色或正常操作区，不能被上一个弹层裁掉。
                failures.push("confirmation footer".to_owned());
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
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
