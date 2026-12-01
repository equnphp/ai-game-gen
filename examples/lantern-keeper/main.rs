mod art;
mod board;
mod storage;

use board::{Level, Round};
use eframe::egui::{self, Color32, Key, RichText, Vec2};

const NIGHT: Color32 = Color32::from_rgb(15, 28, 36);
const LIGHT: Color32 = Color32::from_rgb(251, 198, 107);
const WATER: Color32 = Color32::from_rgb(135, 206, 196);

struct Game {
    levels: Vec<Level>,
    index: usize,
    round: Round,
}

impl Game {
    fn start(&mut self, index: usize) {
        self.index = index;
        self.round = Round::new(&self.levels[index]);
    }

    fn keys(&mut self, ui: &egui::Ui) {
        // 每次物理按键只处理一次，避免系统长按在通关后跳过下一关。
        let keys: Vec<Key> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if !modifiers.command && !modifiers.alt => Some(*key),
                    _ => None,
                })
                .collect()
        });
        for key in keys {
            let delta = match key {
                Key::ArrowLeft | Key::A => (-1, 0),
                Key::ArrowRight | Key::D => (1, 0),
                Key::ArrowUp | Key::W => (0, -1),
                Key::ArrowDown | Key::S => (0, 1),
                Key::Z => {
                    self.round.undo();
                    continue;
                }
                Key::R => {
                    self.start(self.index);
                    continue;
                }
                _ => continue,
            };
            self.round.step(&self.levels[self.index], delta);
        }
    }

    fn map(&mut self, ui: &mut egui::Ui) {
        let level = &self.levels[self.index];
        let area = ui.available_size();
        let tile = (area.x / level.width as f32)
            .min(area.y / level.height as f32)
            .min(72.0)
            .max(1.0);
        let grid = Vec2::new(level.width as f32, level.height as f32) * tile;
        let (area_rect, response) = ui.allocate_exact_size(area, egui::Sense::click());
        let origin = area_rect.center() - grid * 0.5;
        let painter = ui.painter_at(area_rect);
        for y in 0..level.height {
            for x in 0..level.width {
                let at = (x, y);
                let cell = egui::Rect::from_min_size(
                    origin + Vec2::new(x as f32, y as f32) * tile,
                    Vec2::splat(tile),
                );
                art::tile(
                    &painter,
                    cell,
                    x as usize,
                    y as usize,
                    level.walls.contains(&at),
                    level.beacons.contains(&at),
                    self.round.lanterns.contains(&at),
                    self.round.keeper == at,
                );
            }
        }
        if response.clicked()
            && let Some(position) = response.interact_pointer_pos()
        {
            let cell = (position - origin) / tile;
            self.round.step(
                level,
                (
                    cell.x.floor() as i32 - self.round.keeper.0,
                    cell.y.floor() as i32 - self.round.keeper.1,
                ),
            );
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let level = &self.levels[self.index];
        let won = self.round.won(level);
        let last = self.index + 1 == self.levels.len();
        if won {
            let message = if last {
                "全港的灯都亮了，船队可以归航。"
            } else {
                "码头的灯亮了！"
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(message).color(LIGHT).strong());
                if ui
                    .button(if last {
                        "从头再玩"
                    } else {
                        "前往下一关"
                    })
                    .clicked()
                {
                    self.start(if last { 0 } else { self.index + 1 });
                }
            });
        } else {
            ui.label("把每盏金色灯箱推上青色灯座。一次只能推一盏，无法向后拉。");
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (label, delta) in [("←", (-1, 0)), ("↑", (0, -1)), ("↓", (0, 1)), ("→", (1, 0))]
            {
                if ui
                    .add_enabled(
                        !won,
                        egui::Button::new(label).min_size(Vec2::new(40.0, 30.0)),
                    )
                    .clicked()
                {
                    self.round.step(&self.levels[self.index], delta);
                }
            }
            ui.separator();
            if ui
                .add_enabled(self.round.steps() > 0, egui::Button::new("撤回 Z"))
                .clicked()
            {
                self.round.undo();
            }
            if ui.button("重开 R").clicked() {
                self.start(self.index);
            }
        });
        ui.weak("方向键或 WASD 移动，也可点击相邻地格。");
    }
}

impl eframe::App for Game {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.keys(ui);
        egui::Panel::top("header")
            .frame(egui::Frame::NONE.fill(NIGHT).inner_margin(16))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.heading(RichText::new("守灯人").color(LIGHT).size(30.0).strong());
                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "{:02} / {:02}   {}",
                            self.index + 1,
                            self.levels.len(),
                            self.levels[self.index].name
                        ))
                        .color(WATER),
                    );
                });
                ui.label(format!(
                    "已点亮 {} / {}    ·    {} 步",
                    self.round.lit(&self.levels[self.index]),
                    self.levels[self.index].beacons.len(),
                    self.round.steps()
                ));
            });
        egui::Panel::bottom("controls")
            .frame(egui::Frame::NONE.fill(NIGHT).inner_margin(14))
            .show(ui, |ui| self.controls(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(NIGHT).inner_margin(8))
            .show(ui, |ui| self.map(ui));
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let prepare_only = args.len() == 1 && args[0] == "--prepare-project";
    if !args.is_empty() && !prepare_only {
        return Err("用法：lantern-keeper [--prepare-project]".into());
    }
    let (project, levels) = storage::open_levels()?;
    if levels.is_empty() {
        return Err("示例工程没有关卡".into());
    }
    if prepare_only {
        println!("{}\n{} 个场景", project.display(), levels.len());
        return Ok(());
    }
    let round = Round::new(&levels[0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 730.0])
            .with_min_inner_size([420.0, 460.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "守灯人 · GameGen",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            Ok(Box::new(Game {
                levels,
                index: 0,
                round,
            }))
        }),
    )
    .map_err(|e| e.to_string())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("守灯人：{error}");
        std::process::exit(1);
    }
}
