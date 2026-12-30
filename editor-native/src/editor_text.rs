//! 保留 egui 的布局和编辑状态。Android 的软键盘把完整文本和 UTF-16 选区传回同一编辑控件。
use egui::{TextEdit, Ui, Widget, text_edit::TextEditOutput};

pub(crate) fn field(edit: TextEdit<'_>, multiline: bool) -> impl Widget + '_ {
    move |ui: &mut Ui| show(ui, edit, multiline).response.response
}

pub(crate) fn show(ui: &mut Ui, edit: TextEdit<'_>, multiline: bool) -> TextEditOutput {
    #[cfg(target_os = "android")]
    {
        let (mut output, buffer) = edit.show_returning_text(ui);
        android::synchronize(ui, buffer, &mut output, multiline,false);
        output
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = multiline;
        edit.show(ui)
    }
}

// 口令字段从绘制到系统输入法都使用密码模式，不复用普通对话输入的候选词和自动学习。
pub(crate) fn secret(edit:TextEdit<'_>)->impl Widget + '_ {
    move |ui:&mut Ui|{
        let edit=edit.password(true);
        #[cfg(target_os="android")]{
            let (mut output,buffer)=edit.show_returning_text(ui);
            android::synchronize(ui,buffer,&mut output,false,true);
            output.response.response
        }
        #[cfg(not(target_os="android"))]{edit.show(ui).response.response}
    }
}

#[cfg(target_os = "android")]
pub(crate) mod android {
    use super::*;
    use crate::android_entry::edit_text;
    use egui::{
        Id, TextBuffer,
        text::{CCursor, CCursorRange},
    };
    use serde::Deserialize;
    use serde_json::json;
    use std::{cell::RefCell, sync::Arc};

    struct Focus {
        id: Id,
        token: String,
        text: String,
        selection: (usize, usize),
        multiline: bool,
        secret:bool,
        viewport_height: f32,
        ime: Option<egui::output::IMEOutput>,
    }
    thread_local! { static FOCUS: RefCell<Option<Focus>> = const { RefCell::new(None) }; }

    #[derive(Deserialize)]
    struct Incoming {
        text: String,
        start: i32,
        end: i32,
    }

    // UTF-16 的补充字符占两个单元。落在代理对中间的选择器收回到该字符开头。
    fn to_chars(text: &str, units: i32) -> usize {
        let mut offset = 0;
        text.chars()
            .take_while(|c| {
                offset += c.len_utf16();
                offset <= units.max(0) as usize
            })
            .count()
    }

    fn bind(focus: &Focus) {
        let units = |chars| {
            focus
                .text
                .chars()
                .take(chars)
                .map(char::len_utf16)
                .sum::<usize>()
        };
        let _ = edit_text(
            &json!({"op":"bind","id":focus.token,"text":focus.text,"multiline":focus.multiline,"secret":focus.secret,
            "start":units(focus.selection.0),"end":units(focus.selection.1)})
            .to_string(),
        );
    }

    pub(crate) fn attach(ctx: &egui::Context) {
        FOCUS.set(None);
        // 切页可能直接移除编辑框，它没有机会自行报告 lost_focus。
        ctx.on_end_pass(
            "android_text_focus",
            Arc::new(|ui| {
                FOCUS.with_borrow_mut(|slot| {
                    if slot
                        .as_ref()
                        .is_some_and(|f| ui.memory(|m| m.focused()) != Some(f.id))
                        && let Some(old) = slot.take()
                    {
                        let _ = edit_text(&json!({"op":"blur","id":old.token}).to_string());
                    }
                })
            }),
        );
    }

    pub(super) fn synchronize(
        ui: &Ui,
        buffer: &mut dyn TextBuffer,
        output: &mut TextEditOutput,
        multiline: bool,
        secret:bool,
    ) {
        let response = &mut output.response.response;
        if !response.enabled()
            || (!response.has_focus() && !response.lost_focus())
            || !buffer.is_mutable()
        {
            return;
        }
        let selection = output
            .state
            .cursor
            .char_range()
            .map(|r| (r.secondary.index.0, r.primary.index.0))
            .unwrap_or_else(|| {
                let end = buffer.as_str().chars().count();
                (end, end)
            });
        FOCUS.with_borrow_mut(|slot| {
            let id = response.id;
            if !slot.as_ref().is_some_and(|f| f.id == id) || response.gained_focus() {
                if response.has_focus() {
                    let next = Focus {
                        id,
                        token: uuid::Uuid::new_v4().to_string(),
                        text: buffer.as_str().into(),
                        selection,
                        multiline,
                        secret,
                        viewport_height: ui.ctx().viewport_rect().height(),
                        ime: ui.output(|o| o.ime),
                    };
                    bind(&next);
                    *slot = Some(next);
                }
                return;
            }
            let focus = slot.as_mut().unwrap();
            if response.has_focus() && ui.memory(|mem| mem.owns_ime_events(id)) {
                ui.output_mut(|o| {
                    if let Some(current) = o.ime {
                        focus.ime = Some(current);
                    } else if let Some(mut previous) = focus.ime {
                        // 键盘改变视口时编辑框可能暂时被裁切。保留同一输入连接，
                        // 直到外层滚动完成，否则 winit 会反复关闭和重新打开键盘。
                        previous.should_interrupt_composition = false;
                        o.ime = Some(previous);
                    }
                });
            }
            let height = ui.ctx().viewport_rect().height();
            if response.has_focus() && height < focus.viewport_height {
                // 输入法展开使可见区域变矮，只在收缩时把当前输入带入父级滚动区。
                response.scroll_to_me(None);
            }
            focus.viewport_height = height;
            // 只把当前焦点归属的输入写给原字段。按键盘真实范围接受删除、粘贴和组合替换。
            let reply = edit_text(&json!({"op":"read","id":focus.token}).to_string())
                .ok()
                .and_then(|s| serde_json::from_str::<Incoming>(&s).ok());
            if let Some(mut value) = reply {
                let mut start = to_chars(&value.text, value.start);
                let mut end = to_chars(&value.text, value.end);
                let filtered = !multiline && value.text.contains(['\r', '\n']);
                if filtered {
                    let count = |n| {
                        value
                            .text
                            .chars()
                            .take(n)
                            .filter(|c| !matches!(c, '\r' | '\n'))
                            .count()
                    };
                    start = count(start);
                    end = count(end);
                    value.text.retain(|c| !matches!(c, '\r' | '\n'));
                }
                if buffer.as_str() != value.text {
                    buffer.replace_with(&value.text);
                    response.mark_changed();
                }
                let mut range = CCursorRange::one(CCursor::new(end));
                range.secondary = CCursor::new(start);
                output.state.cursor.set_char_range(Some(range));
                output.state.clone().store(ui.ctx(), id);
                output.cursor_range = Some(range);
                focus.text = value.text;
                focus.selection = (start, end);
                if filtered {
                    bind(focus);
                }
                ui.ctx().request_repaint();
            } else if buffer.as_str() != focus.text || selection != focus.selection {
                focus.text = buffer.as_str().into();
                focus.selection = selection;
                bind(focus);
            }
        });
    }
}
