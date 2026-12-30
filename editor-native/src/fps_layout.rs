//! 未采用的关卡允许暂时没有出生点或目标。试跑前由正式几何校验器检查整张图。
use super::*;
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Tool {
    #[default]
    Spawn,
    Target,
    Cover,
    Site,
    Remove,
}
pub(super) fn blank(name: &str) -> Value {
    json!({"format":"gg-scene3d-target-range-proposal/2","name":name.chars().take(80).collect::<String>(),
        "arena":{"widthM":32,"depthM":32,"cover":[]},"spawn":null,"targets":[],"goal":"hit_all_targets",
        "combat":{"mode":"combat","weapon":"mp5","recoil":"standard","ballistics":"projectile","hitReaction":"regional",
        "enemy":{"outfit":"urban","goggles":"smoke","armor":"black"}}})
}
fn position(v: &Value) -> Option<[f64; 2]> {
    if v.is_array() {
        Some([v[0].as_f64()?, v[1].as_f64()?])
    } else {
        Some([v["xM"].as_f64()?, v["zM"].as_f64()?])
    }
}
fn place(d: &Value, tool: Tool, x: f64, z: f64) -> Option<Value> {
    let mut out = d.clone();
    let a = &d["arena"];
    if !x.is_finite()
        || !z.is_finite()
        || x.abs() >= a["widthM"].as_f64()? / 2.
        || z.abs() >= a["depthM"].as_f64()? / 2.
    {
        return None;
    }
    match tool {
        Tool::Spawn => {
            out["spawn"] =
                json!({"xM":x,"zM":z,"yawCdeg":d["spawn"]["yawCdeg"].as_i64().unwrap_or_default()})
        }
        Tool::Target => {
            let list = out["targets"].as_array_mut()?;
            if list.len() >= if d["goal"] == "defuse" { 6 } else { 12 } {
                return None;
            }
            list.push(json!({"xM":x,"zM":z,"centerYM":1.2,"halfExtentM":0.35}))
        }
        Tool::Cover => {
            let list = out["arena"]["cover"].as_array_mut()?;
            if list.len() >= 16 {
                return None;
            }
            list.push(json!({"xM":x,"zM":z,"widthM":2,"depthM":2,"heightM":2}))
        }
        Tool::Site => {
            let sites = out["objective"]["sites"].as_array_mut()?;
            if sites.len() >= 2 {
                return None;
            }
            sites.push(json!([x, z]))
        }
        Tool::Remove => {
            let mut closest = None;
            let mut radius = 2.;
            for k in ["/targets", "/arena/cover", "/objective/sites"] {
                if let Some(items) = d.pointer(k).and_then(Value::as_array) {
                    for (idx, item) in items.iter().enumerate() {
                        let [px, pz] = position(item)?;
                        let dist = (px - x).hypot(pz - z);
                        if dist < radius {
                            radius = dist;
                            closest = Some((k, idx))
                        }
                    }
                }
            }
            let (k, idx) = closest?;
            out.pointer_mut(k)?.as_array_mut()?.remove(idx);
        }
    }
    Some(out)
}
fn mode(d: &Value) -> Value {
    let mut v = d.clone();
    if v["goal"] == "defuse" {
        v["format"] = json!("gg-scene3d-target-range-proposal/2");
        v["goal"] = json!("hit_all_targets");
        v["combat"]["mode"] = json!("range");
        v.as_object_mut().unwrap().remove("objective");
    } else if v["combat"]["mode"] == "range" {
        v["combat"]["mode"] = json!("combat")
    } else {
        v["format"] = json!("gg-scene3d-target-range-proposal/3");
        v["goal"] = json!("defuse");
        v["objective"] =
            json!({"sites":[],"fuseSeconds":40,"roundsToWin":1,"plan":"split","theme":"harbor"});
    }
    v
}
pub(super) fn render(g: &mut Graph, u: &mut Ui, i: usize, enabled: bool) {
    let d = &g.draft.data;
    let a = &d["arena"];
    let Some((w, h)) = a["widthM"].as_f64().zip(a["depthM"].as_f64()) else {
        return;
    };
    let ops = d["goal"] == "defuse";
    let l = |key| word(i, key);
    let editable = enabled && g.version == 0;
    let mut change = None;
    if d["combat"].is_object() {
        let k = if ops {
            "Defuse"
        } else if d["combat"]["mode"] == "range" {
            "Training"
        } else {
            "Combat"
        };
        if timeline::button_row(
            u,
            "fps-mode",
            &format!("{} · {}  ›", l("Mode"), l(k)),
            false,
            editable,
        ) {
            change = Some(mode(d));
            g.tool = Tool::Spawn;
        }
    }
    let mut tools = vec![
        (Tool::Spawn, "Spawn"),
        (Tool::Target, "Target"),
        (Tool::Cover, "Cover"),
        (Tool::Remove, "Remove"),
    ];
    if ops {
        tools.push((Tool::Site, "Sites"))
    }
    let width = u.available_width();
    let row = u.allocate_space(vec2(width, 47.)).1;
    let dx = width / tools.len() as f32;
    for (j, (tool, key)) in tools.into_iter().enumerate() {
        let r = rect(row.left() + j as f32 * dx, row.top(), dx - 3., 44.);
        if button(
            u,
            r,
            &format!("fps-tool-{j}"),
            l(key),
            g.tool == tool,
            editable,
        ) {
            g.tool = tool
        }
    }
    let scale = (width / w as f32).min(255. / h as f32);
    let r = u.allocate_space(vec2(w as f32 * scale, h as f32 * scale)).1;
    fill(u, r, 5, BG);
    u.painter()
        .rect_stroke(r, 4., Stroke::new(1., BORDER), egui::StrokeKind::Inside);
    let at = |pt: [f64; 2]| r.center() + vec2(pt[0] as f32, pt[1] as f32) * scale;
    for (items, c) in [
        (&a["cover"], MUTED),
        (&d["targets"], AMBER),
        (&d["objective"]["sites"], LINK),
    ] {
        for (j, obj) in items.as_array().into_iter().flatten().enumerate() {
            if let Some(pt) = position(obj) {
                let p = at(pt);
                if obj.is_array() {
                    u.painter().circle_stroke(p, 8., Stroke::new(2., c));
                    center(
                        u,
                        Rect::from_center_size(p, vec2(16., 16.)),
                        if j == 0 { "A" } else { "B" },
                        10.,
                        true,
                        c,
                    )
                } else if let Some(b) = obj["widthM"].as_f64() {
                    let size = vec2(b as f32, obj["depthM"].as_f64().unwrap_or(1.) as f32) * scale;
                    fill(u, Rect::from_center_size(p, size), 2, c)
                } else {
                    u.painter().circle_filled(p, 5., c);
                    center(
                        u,
                        Rect::from_center_size(p + vec2(0., -11.), vec2(26., 14.)),
                        &(j + 1).to_string(),
                        10.,
                        true,
                        INK,
                    )
                }
            }
        }
    }
    if let Some(pt) = position(&d["spawn"]) {
        let p = at(pt);
        let yaw = (d["spawn"]["yawCdeg"].as_f64().unwrap_or_default() as f32 / 100.).to_radians();
        u.painter().circle_filled(p, 5., BLUE);
        u.painter()
            .arrow(p, vec2(yaw.sin(), -yaw.cos()) * 15., Stroke::new(1.5, BLUE));
    }
    let click = u.interact(r, u.id().with("fps-layout"), egui::Sense::click());
    if click.clicked()
        && editable
        && let Some(p) = click.interact_pointer_pos()
    {
        let q = (p - r.center()) / scale;
        let snap = |v: f32| f64::from((v * 2.).round() / 2.);
        change = place(d, g.tool, snap(q.x), snap(q.y));
        if change.is_none() {
            g.error = Some(l("Edit rejected").into())
        }
    }
    let msg = if d["spawn"].is_null() || d["targets"].as_array().is_none_or(|t| t.len() < 2) {
        "Need spawn and two targets"
    } else {
        "Tap map to place"
    };
    timeline::paragraph(u, l(msg), 13., MUTED);
    if let Some(v) = change {
        g.edit("", v)
    }
}
#[test]
fn empty_author_map_uses_the_real_compiler() {
    let mut m = blank("Flow");
    assert!(android_fps::validate(&m.to_string()).is_err());
    for (tool, x, z) in [
        (Tool::Spawn, 0., 6.),
        (Tool::Target, -4., -5.),
        (Tool::Target, 5., -5.),
        (Tool::Cover, 6., 1.),
    ] {
        m = place(&m, tool, x, z).unwrap()
    }
    let verified = android_fps::validate_layout(&m.to_string(), true).unwrap();
    let (_, rules) =
        crate::range_objects::convert(&verified, &Uuid::new_v4().to_string(), Uuid::new_v4())
            .unwrap();
    assert_eq!(rules["targetObjectIds"].as_array().unwrap().len(), 2);
    assert!(place(&m, Tool::Target, 17., 0.).is_none());
    let mut bomb = mode(&m);
    assert!(android_fps::validate_layout(&bomb.to_string(), true).is_err());
    for x in [-8., 8.] {
        bomb = place(&bomb, Tool::Site, x, -9.).unwrap()
    }
    assert!(android_fps::validate_layout(&bomb.to_string(), true).is_ok());
    let fewer = place(&m, Tool::Remove, 5., -5.).unwrap();
    assert!(android_fps::validate_layout(&fewer.to_string(), true).is_err());
}
