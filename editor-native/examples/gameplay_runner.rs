//! 无窗口宿主示例。每行一个 JSON 命令和一次回执。宿主不解析资源路径，也不执行脚本。
//! cargo run --example gameplay_runner --locked --offline
use gamegen_editor_native::gameplay::{Game, Request, Session, View};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
enum Command {
    Open {
        game: Game,
        run: Uuid,
        save: Option<String>,
    },
    Act(Request),
    Preview(Request),
    Read {
        view: Option<View>,
    },
    Save,
    Range {
        unit: u16,
    },
    Route {
        unit: u16,
        to: u16,
    },
}
fn respond(current: &mut Option<Session>, line: &[u8]) -> Result<Value, &'static str> {
    let command: Command = serde_json::from_slice(line).map_err(|_| "GAMEPLAY_FORMAT")?;
    if let Command::Open { game, run, save } = command {
        // 先验证新会话与存档。失败时仍可从旧游标继续。
        let session = match save {
            Some(raw) => game.resume(run, raw.as_bytes())?,
            None => game.start(run)?,
        };
        let reply =
            json!({"cursor":session.cursor(),"frame":session.frame(),"poses":session.poses()});
        *current = Some(session);
        return Ok(reply);
    }
    let s = current.as_mut().ok_or("GAMEPLAY_NO_SESSION")?;
    match command {
        Command::Open { .. } => unreachable!(),
        Command::Act(r) => {
            let receipt = s.advance(&r)?;
            Ok(json!({"receipt":receipt,"cursor":s.cursor(),"frame":s.frame(),"poses":s.poses()}))
        }
        Command::Preview(r) => Ok(json!({"cursor":s.cursor(),"candidate":s.preview(&r)?})),
        Command::Read { view } => Ok(
            json!({"cursor":s.cursor(),"frame":s.frame(),"poses":s.poses_for(view.unwrap_or(s.view()))}),
        ),
        Command::Save => Ok(
            json!({"cursor":s.cursor(),"save":String::from_utf8(s.save()?).map_err(|_|"GAMEPLAY_FORMAT")?}),
        ),
        Command::Range { unit } => Ok(json!({"cursor":s.cursor(),"cells":s.reachable(unit)?})),
        Command::Route { unit, to } => Ok(json!({"cursor":s.cursor(),"route":s.route(unit,to)?})),
    }
}
fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut session = None;
    // 存档以 JSON 字符串传输，需给转义和同包规则留出空间。
    const LIMIT: u64 = 18 * 1024 * 1024;
    loop {
        let mut line = Vec::new();
        let n = (&mut input).take(LIMIT + 1).read_until(b'\n', &mut line)? as u64;
        if n == 0 {
            break;
        }
        let response = if n > LIMIT {
            Err("GAMEPLAY_LIMIT")
        } else {
            respond(&mut session, &line)
        };
        let body = match response {
            Ok(data) => json!({"ok":true,"data":data}),
            Err(code) => json!({"ok":false,"code":code}),
        };
        serde_json::to_writer(&mut output, &body)?;
        output.write_all(b"\n")?;
        output.flush()?;
        if n > LIMIT {
            break;
        }
    }
    Ok(())
}
