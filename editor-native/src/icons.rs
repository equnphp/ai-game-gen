//! 设计稿 `authoring-3d-ui-20261206-draft.1` 的 24 网格线性图标。
//! 图形按原稿 `<svg class="ico" viewBox="0 0 24 24">` 的内联标记逐字登记，运行时矢量绘制：
//! 不随 DPI 变糊，可按状态着色，也不必为每种尺寸和颜色各存一张切图。
use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke};
use std::{collections::HashMap, sync::OnceLock};

pub(crate) struct Icon {
    /// 中文名，与设计交付里的图标含义一致。
    pub(crate) name: &'static str,
    /// 原稿内联图形标记，只允许 path、rect、circle。
    body: &'static str,
}

pub(crate) const ICONS: &[Icon] = &[
    Icon { name: "立方体", body: r#"<path d="m12 3 8 4.5v9L12 21l-8-4.5v-9L12 3zm0 9 8-4.5m-8 4.5L4 7.5m8 4.5v9"/>"# },
    Icon { name: "加号", body: r#"<path d="M12 5v14M5 12h14"/>"# },
    Icon { name: "文件夹", body: r#"<path d="M3 19V5h7l2 2h9v12z"/>"# },
    Icon { name: "叠层", body: r#"<path d="m12 3 9 5-9 5-9-5 9-5Zm-9 9 9 5 9-5M3 16l9 5 9-5"/>"# },
    Icon { name: "地图", body: r#"<path d="m3 6 6-3 6 3 6-3v15l-6 3-6-3-6 3V6Zm6-3v15m6-12v15"/>"# },
    Icon {
        name: "节点",
        body: concat!(
            r#"<rect x="3" y="3" width="6" height="6" rx="1"/><rect x="15" y="15" width="6" height="6" rx="1"/>"#,
            r#"<path d="M6 9v9h9m0-15h6v6h-6zM9 6h6"/>"#,
        ),
    },
    Icon { name: "对话", body: r#"<path d="M20 4H4v13h4v4l5-4h7zM8 9h8m-8 4h5"/>"# },
    Icon { name: "播放", body: r#"<path d="m8 4 13 8-13 8V4z"/>"# },
    Icon { name: "历史", body: r#"<path d="M3 12a9 9 0 1 0 2-5m-2-3v5h5m4-2v5l3 2"/>"# },
    Icon {
        name: "图像",
        body: r#"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8" cy="9" r="1.5"/><path d="m4 17 5-4 3 2 4-5 4 4"/>"#,
    },
    Icon {
        name: "影片",
        body: r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M7 5v14m10-14v14m-14-9h4m-4 4h4m10-4h4m-4 4h4"/>"#,
    },
    Icon { name: "组件包", body: r#"<path d="M3 7h18v14H3zm0 0 3-4h12l3 4M9 12h6"/>"# },
    Icon { name: "警告", body: r#"<path d="M12 3 2.5 20h19L12 3zm0 6v5m0 3v.25"/>"# },
    Icon { name: "对勾", body: r#"<path d="m4 12 5 5L20 6"/>"# },
    // 场景树按对象类型的图标，来自 authoring-ui-clarifications-20261207-draft.2/icons。
    Icon { name: "角色", body: r#"<circle cx="12" cy="6" r="3"/><path d="M6 21v-4a6 6 0 0 1 12 0v4M9 15v6m6-6v6"/>"# },
    Icon { name: "钥匙", body: r#"<circle cx="8" cy="8" r="4"/><path d="m11 11 9 9m-4-4 3-3m-6 0 3-3"/>"# },
    Icon { name: "门", body: r#"<path d="M4 21h16M6 21V3h12v18M15 12h.2"/>"# },
    Icon { name: "检查点", body: r#"<path d="M5 22V3m0 0h13l-3 4 3 4H5"/><path d="m8 7 2 2 3-4"/>"# },
    Icon { name: "坡道", body: r#"<path d="M3 20h18V5L3 20Zm4-3h4m0-3h4m0-3h4"/>"# },
    Icon { name: "触发区", body: r#"<rect x="4" y="4" width="16" height="16" rx="3" stroke-dasharray="2 3"/><path d="M8 12h8m-4-4v8"/>"# },
    Icon { name: "出口", body: r#"<path d="M10 3H4v18h6m2-9h9m-4-4 4 4-4 4"/>"# },
    Icon { name: "信息", body: r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v6m0-10v.3"/>"# },
    Icon { name: "产物状态提示", body: r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7v1"/>"# },
    Icon { name: "产物清单", body: r#"<path d="m12 2 9 5v10l-9 5-9-5V7l9-5Zm0 10 9-5M3 7l9 5v10"/>"# },
    Icon { name: "产物详情箭头", body: r#"<path d="M4 12h15m-5-6 6 6-6 6"/>"# },
    Icon { name: "箭头", body: r#"<path d="M5 12h14m-6-6 6 6-6 6"/>"# },
    Icon { name: "旋转", body: r#"<path d="M20 11a8 8 0 1 1-3-6m3-2v6h-6"/>"# },
    Icon { name: "移动", body: r#"<path d="M12 3v18M3 12h18M9 6l3-3 3 3m-6 12 3 3 3-3M6 9l-3 3 3 3m12-6 3 3-3 3"/>"# },
    Icon { name: "缩放", body: r#"<path d="M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5M9 15l6-6"/>"# },
    Icon { name: "上传", body: r#"<path d="M12 16V3m-5 5 5-5 5 5M4 16v5h16v-5"/>"# },
    Icon { name: "搜索", body: r#"<circle cx="10" cy="10" r="6"/><path d="m15 15 5 5"/>"# },
    Icon { name: "锁", body: r#"<rect x="5" y="10" width="14" height="11" rx="2"/><path d="M8 10V7a4 4 0 1 1 8 0v3m-4 4v3"/>"# },
    Icon { name: "眼睛", body: r#"<path d="M2 12s4-6 10-6 10 6 10 6-4 6-10 6S2 12 2 12Z"/><circle cx="12" cy="12" r="2.5"/>"# },
    Icon { name: "地球", body: r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c4 3 4 15 0 18-4-3-4-15 0-18Z"/>"# },
    Icon { name: "手机", body: r#"<rect x="7" y="2" width="10" height="20" rx="2"/><path d="M11 18h2"/>"# },
    Icon { name: "显示器", body: r#"<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8m-4-4v4"/>"# },
    Icon { name: "链接", body: r#"<path d="M10 14l4-4m-7 3-2 2a3 3 0 0 0 4 4l4-4m-2-6 4-4a3 3 0 0 1 4 4l-2 2"/>"# },
    Icon { name: "滑杆", body: r#"<path d="M4 6h16M4 12h16M4 18h16M8 3v6m8 0v6m-6 0v6"/>"# },
    Icon { name: "停止", body: r#"<rect x="6" y="6" width="12" height="12" rx="1"/>"# },
    Icon { name: "相机", body: r#"<path d="M3 7h5l2-3h4l2 3h5v13H3z"/><circle cx="12" cy="13" r="3"/>"# },
    Icon { name: "网格", body: r#"<path d="M4 4h16v16H4zm8 0v16M4 12h16"/>"# },
];

#[derive(Clone, Copy, PartialEq)]
struct Point {
    x: f32,
    y: f32,
}

struct StrokePath {
    points: Vec<Pos2>,
    closed: bool,
}

struct Circle {
    center: Pos2,
    radius: f32,
}

#[derive(Default)]
struct Geometry {
    paths: Vec<StrokePath>,
    circles: Vec<Circle>,
    /// 带 stroke-dasharray 的虚线轮廓，附带原稿的实线段与间隔长度（24 网格单位）。
    dashed: Vec<(StrokePath, (f32, f32))>,
}

/// 曲线按固定段数展平；24 网格下足以保持圆头与弧线轮廓。
const CURVE_SEGMENTS: usize = 20;
const QUADRATIC_SEGMENTS: usize = 14;

fn geometry(name: &str) -> Option<&'static Geometry> {
    static TABLE: OnceLock<HashMap<&'static str, Geometry>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            ICONS.iter()
                .map(|icon| {
                    let mut parsed = Geometry::default();
                    parse_body(icon.body, &mut parsed);
                    (icon.name, parsed)
                })
                .collect()
        })
        .get(name)
}

fn parse_body(body: &str, out: &mut Geometry) {
    let mut rest = body;
    while let Some(start) = rest.find('<') {
        let Some(end) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start + 1..start + end];
        let split = tag
            .find(char::is_whitespace)
            .unwrap_or(tag.len())
            .min(tag.len());
        let (name, text) = tag.split_at(split);
        let attributes = attributes(text);
        match name {
            "path" => {
                if let Some(data) = attributes.get("d") {
                    out.paths.extend(parse_path(data));
                }
            }
            "rect" => {
                let path = rectangle(&attributes);
                let dashes = attributes.get("stroke-dasharray").and_then(|value| {
                    let mut numbers = value.split_whitespace().map(|item| item.parse::<f32>().ok());
                    match (numbers.next(), numbers.next()) {
                        (Some(Some(on)), Some(Some(off))) => Some((on, off)),
                        _ => None,
                    }
                });
                match dashes {
                    Some(dash) => out.dashed.push((path, dash)),
                    None => out.paths.push(path),
                }
            }
            "circle" => out.circles.push(Circle {
                center: Pos2::new(number(&attributes, "cx", 0.), number(&attributes, "cy", 0.)),
                radius: number(&attributes, "r", 0.),
            }),
            other => debug_assert!(false, "未登记的图标图形：{other}"),
        }
        rest = &rest[start + end + 1..];
    }
}

fn attributes(text: &str) -> HashMap<&str, &str> {
    let mut result = HashMap::new();
    let mut rest = text;
    while let Some(equals) = rest.find('=') {
        let name = rest[..equals].trim();
        let Some(open) = rest[equals + 1..].find('"') else {
            break;
        };
        let value_start = equals + 1 + open + 1;
        let Some(close) = rest[value_start..].find('"') else {
            break;
        };
        if !name.is_empty() {
            result.insert(name, &rest[value_start..value_start + close]);
        }
        rest = &rest[value_start + close + 1..];
    }
    result
}

fn number(attributes: &HashMap<&str, &str>, key: &str, fallback: f32) -> f32 {
    attributes.get(key).and_then(|v| v.parse().ok()).unwrap_or(fallback)
}

fn rectangle(attributes: &HashMap<&str, &str>) -> StrokePath {
    let x = number(attributes, "x", 0.);
    let y = number(attributes, "y", 0.);
    let width = number(attributes, "width", 0.);
    let height = number(attributes, "height", 0.);
    let radius = number(attributes, "rx", 0.).min(width / 2.).min(height / 2.);
    let corners = [
        (x + width - radius, y + radius, -90.),
        (x + width - radius, y + height - radius, 0.),
        (x + radius, y + height - radius, 90.),
        (x + radius, y + radius, 180.),
    ];
    if radius == 0. {
        return StrokePath {
            points: vec![
                Pos2::new(x, y),
                Pos2::new(x + width, y),
                Pos2::new(x + width, y + height),
                Pos2::new(x, y + height),
            ],
            closed: true,
        };
    }
    let mut points = Vec::new();
    for (cx, cy, from) in corners {
        for step in 0..=5 {
            let angle = (from + step as f32 * 18.) * std::f32::consts::PI / 180.;
            points.push(Pos2::new(cx + radius * angle.cos(), cy + radius * angle.sin()));
        }
    }
    StrokePath {
        points,
        closed: true,
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn skip(&mut self) {
        while self
            .bytes
            .get(self.at)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b','))
        {
            self.at += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.at;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.at += 1;
        }
        let mut digits = 0;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
            digits += 1;
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.at += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            self.at = start;
            return None;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let mark = self.at;
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.peek().is_some_and(|b| b.is_ascii_digit()) {
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.at += 1;
                }
            } else {
                self.at = mark;
            }
        }
        std::str::from_utf8(&self.bytes[start..self.at])
            .ok()?
            .parse()
            .ok()
    }
    // 弧线的两个标志是不加分隔符的单字符，例如 a9 9 0 10 2-5。
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        match self.peek() {
            Some(b'0') => {
                self.at += 1;
                Some(false)
            }
            Some(b'1') => {
                self.at += 1;
                Some(true)
            }
            _ => None,
        }
    }
}

fn parse_path(data: &str) -> Vec<StrokePath> {
    let mut cursor = Cursor {
        bytes: data.as_bytes(),
        at: 0,
    };
    let mut paths = Vec::new();
    let mut points: Vec<Pos2> = Vec::new();
    let mut command = 0u8;
    let mut read = 0;
    let mut current = Point { x: 0., y: 0. };
    let mut origin = current;
    let mut last_cubic = None;
    let mut last_quadratic = None;
    loop {
        cursor.skip();
        let Some(next) = cursor.peek() else {
            break;
        };
        if next.is_ascii_alphabetic() {
            command = next;
            cursor.at += 1;
            read = 0;
        } else if command == 0 {
            break;
        }
        // 同一命令后继续出现的坐标是隐式重复；M 之后的隐式重复表示线段。
        let upper = command.to_ascii_uppercase();
        let upper = if upper == b'M' && read >= 2 { b'L' } else { upper };
        let relative = command.is_ascii_lowercase();
        match upper {
            b'Z' => {
                if !points.is_empty() {
                    paths.push(StrokePath {
                        points: std::mem::take(&mut points),
                        closed: true,
                    });
                }
                current = origin;
                last_cubic = None;
                last_quadratic = None;
                command = 0;
                continue;
            }
            b'M' | b'L' | b'T' => {
                let (Some(x), Some(y)) = (cursor.number(), cursor.number()) else {
                    break;
                };
                if upper == b'T' {
                    let control = last_quadratic.unwrap_or(current);
                    let end = if relative {
                        Point {
                            x: current.x + x,
                            y: current.y + y,
                        }
                    } else {
                        Point { x, y }
                    };
                    quadratic(current, control, end, &mut points);
                    current = end;
                } else {
                    line_to(&mut current, &mut points, relative, Point { x, y });
                    if upper == b'M' {
                        origin = current;
                    }
                }
                last_cubic = None;
                if upper != b'T' {
                    last_quadratic = None;
                }
                read += 2;
            }
            b'H' | b'V' => {
                let Some(value) = cursor.number() else {
                    break;
                };
                let point = if upper == b'H' {
                    Point {
                        x: value,
                        y: if relative { 0. } else { current.y },
                    }
                } else {
                    Point {
                        x: if relative { 0. } else { current.x },
                        y: value,
                    }
                };
                line_to(&mut current, &mut points, relative, point);
                last_cubic = None;
                last_quadratic = None;
                read += 1;
            }
            b'C' | b'S' => {
                let count = if upper == b'C' { 6 } else { 4 };
                let Some(read_values) = numbers(&mut cursor, count) else {
                    break;
                };
                let mut values = [0f32; 6];
                values[..count].copy_from_slice(&read_values);
                let absolute = |index: usize| {
                    let point = Point {
                        x: values[index],
                        y: values[index + 1],
                    };
                    if relative {
                        Point {
                            x: current.x + point.x,
                            y: current.y + point.y,
                        }
                    } else {
                        point
                    }
                };
                let first = if upper == b'C' {
                    absolute(0)
                } else {
                    last_cubic.unwrap_or(current)
                };
                let second = absolute(if upper == b'C' { 2 } else { 0 });
                let end = absolute(if upper == b'C' { 4 } else { 2 });
                cubic(current, first, second, end, &mut points);
                last_cubic = Some(Point {
                    x: 2. * end.x - second.x,
                    y: 2. * end.y - second.y,
                });
                last_quadratic = None;
                current = end;
                read += count as u8;
            }
            b'Q' => {
                let values = [cursor.number(), cursor.number(), cursor.number(), cursor.number()];
                let [Some(cx), Some(cy), Some(x), Some(y)] = values else {
                    break;
                };
                let map = |x: f32, y: f32| {
                    if relative {
                        Point {
                            x: current.x + x,
                            y: current.y + y,
                        }
                    } else {
                        Point { x, y }
                    }
                };
                let (control, end) = (map(cx, cy), map(x, y));
                quadratic(current, control, end, &mut points);
                last_quadratic = Some(Point {
                    x: 2. * end.x - control.x,
                    y: 2. * end.y - control.y,
                });
                last_cubic = None;
                current = end;
                read += 4;
            }
            b'A' => {
                let values = [
                    cursor.number(),
                    cursor.number(),
                    cursor.number(),
                    cursor.flag().map(|flag| flag as u8 as f32),
                    cursor.flag().map(|flag| flag as u8 as f32),
                    cursor.number(),
                    cursor.number(),
                ];
                let [Some(rx), Some(ry), Some(rotation), Some(large), Some(sweep), Some(x), Some(y)] =
                    values
                else {
                    break;
                };
                let end = if relative {
                    Point {
                        x: current.x + x,
                        y: current.y + y,
                    }
                } else {
                    Point { x, y }
                };
                arc(current, end, rx, ry, rotation, large == 1., sweep == 1., &mut points);
                last_cubic = None;
                last_quadratic = None;
                current = end;
                read += 7;
            }
            _ => break,
        }
    }
    if !points.is_empty() {
        paths.push(StrokePath {
            points,
            closed: false,
        });
    }
    paths
}

fn numbers(cursor: &mut Cursor<'_>, count: usize) -> Option<Vec<f32>> {
    (0..count).map(|_| cursor.number()).collect()
}

fn line_to(current: &mut Point, points: &mut Vec<Pos2>, relative: bool, point: Point) {
    let absolute = if relative {
        Point {
            x: current.x + point.x,
            y: current.y + point.y,
        }
    } else {
        point
    };
    points.push(Pos2::new(absolute.x, absolute.y));
    *current = absolute;
}

fn cubic(from: Point, a: Point, b: Point, to: Point, out: &mut Vec<Pos2>) {
    for index in 1..=CURVE_SEGMENTS {
        let t = index as f32 / CURVE_SEGMENTS as f32;
        let u = 1. - t;
        out.push(Pos2::new(
            u * u * u * from.x + 3. * u * u * t * a.x + 3. * u * t * t * b.x + t * t * t * to.x,
            u * u * u * from.y + 3. * u * u * t * a.y + 3. * u * t * t * b.y + t * t * t * to.y,
        ));
    }
}

fn quadratic(from: Point, control: Point, to: Point, out: &mut Vec<Pos2>) {
    for index in 1..=QUADRATIC_SEGMENTS {
        let t = index as f32 / QUADRATIC_SEGMENTS as f32;
        let u = 1. - t;
        out.push(Pos2::new(
            u * u * from.x + 2. * u * t * control.x + t * t * to.x,
            u * u * from.y + 2. * u * t * control.y + t * t * to.y,
        ));
    }
}

// 端点参数换算成圆心参数，按 SVG 规范处理半径为零、半径放大和掠过方向。
fn arc(
    from: Point,
    to: Point,
    rx: f32,
    ry: f32,
    rotation: f32,
    large: bool,
    sweep: bool,
    out: &mut Vec<Pos2>,
) {
    if (from.x - to.x).abs() < 1e-6 && (from.y - to.y).abs() < 1e-6 || rx == 0. || ry == 0. {
        out.push(Pos2::new(to.x, to.y));
        return;
    }
    let (rx, ry) = (rx.abs(), ry.abs());
    let phi = rotation * std::f32::consts::PI / 180.;
    let (cos, sin) = (phi.cos(), phi.sin());
    let half = Point {
        x: (from.x - to.x) / 2.,
        y: (from.y - to.y) / 2.,
    };
    let prime = Point {
        x: cos * half.x + sin * half.y,
        y: -sin * half.x + cos * half.y,
    };
    let ratio = prime.x * prime.x / (rx * rx) + prime.y * prime.y / (ry * ry);
    let (rx, ry) = if ratio > 1. {
        let scale = ratio.sqrt();
        (rx * scale, ry * scale)
    } else {
        (rx, ry)
    };
    let numerator = rx * rx * ry * ry - rx * rx * prime.y * prime.y - ry * ry * prime.x * prime.x;
    let denominator = rx * rx * prime.y * prime.y + ry * ry * prime.x * prime.x;
    let sign = if large == sweep { -1. } else { 1. };
    let coefficient = sign * (numerator / denominator).max(0.).sqrt();
    let center = Point {
        x: coefficient * rx * prime.y / ry,
        y: coefficient * -ry * prime.x / rx,
    };
    let angle = |point: Point| point.y.atan2(point.x);
    let start = Point {
        x: (prime.x - center.x) / rx,
        y: (prime.y - center.y) / ry,
    };
    let finish = Point {
        x: (-prime.x - center.x) / rx,
        y: (-prime.y - center.y) / ry,
    };
    let mut span = angle(finish) - angle(start);
    if !sweep && span > 0. {
        span -= 2. * std::f32::consts::PI;
    } else if sweep && span < 0. {
        span += 2. * std::f32::consts::PI;
    }
    let absolute = Point {
        x: cos * center.x - sin * center.y + (from.x + to.x) / 2.,
        y: sin * center.x + cos * center.y + (from.y + to.y) / 2.,
    };
    let beginning = angle(start);
    let segments = (span.abs() / (std::f32::consts::PI / 12.)).ceil().max(4.) as usize;
    for index in 1..=segments {
        let theta = beginning + span * index as f32 / segments as f32;
        out.push(Pos2::new(
            absolute.x + rx * theta.cos() * cos - ry * theta.sin() * sin,
            absolute.y + rx * theta.cos() * sin + ry * theta.sin() * cos,
        ));
    }
}

/// 在矩形内按原稿 1.65 描边绘制图标；返回是否找到了该图标。
pub(crate) fn paint(painter: &egui::Painter, rect: Rect, name: &str, color: Color32) -> bool {
    let Some(parsed) = geometry(name) else {
        return false;
    };
    let scale = rect.width().min(rect.height()) / 24.;
    let map = |point: &Pos2| Pos2::new(rect.min.x + point.x * scale, rect.min.y + point.y * scale);
    let width = 1.65 * scale;
    let stroke = Stroke::new(width, color);
    for path in &parsed.paths {
        if path.points.len() < 2 {
            continue;
        }
        let points = path.points.iter().map(map).collect::<Vec<_>>();
        painter.add(if path.closed {
            Shape::closed_line(points.clone(), stroke)
        } else {
            Shape::line(points.clone(), stroke)
        });
        // 原稿使用圆头和圆角连接；egui 的路径描边不带端点样式，用同宽圆点补齐。
        for point in points {
            painter.circle_filled(point, width / 2., color);
        }
    }
    for circle in &parsed.circles {
        painter.circle_stroke(map(&circle.center), circle.radius * scale, stroke);
    }
    for (path, (on, off)) in &parsed.dashed {
        paint_dashes(painter, path, *on * scale, *off * scale, &map, stroke, width, color);
    }
    true
}

/// 沿轮廓按「实线段、间隔」交替描边；闭合轮廓补上回到起点的最后一段。
fn paint_dashes(
    painter: &egui::Painter,
    path: &StrokePath,
    on: f32,
    off: f32,
    map: &impl Fn(&Pos2) -> Pos2,
    stroke: Stroke,
    width: f32,
    color: Color32,
) {
    let Some(first) = path.points.first().map(map) else { return };
    let mut points = path.points.iter().map(map).collect::<Vec<_>>();
    if path.closed && points.last() != Some(&first) {
        points.push(first);
    }
    let (mut drawing, mut remaining) = (true, on);
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let span = end - start;
        let length = span.length();
        let mut at = 0.;
        while at < length {
            let take = remaining.min(length - at);
            if drawing {
                let from = start + span * (at / length);
                let to = start + span * ((at + take) / length);
                painter.add(Shape::line(vec![from, to], stroke));
                painter.circle_filled(from, width / 2., color);
                painter.circle_filled(to, width / 2., color);
            }
            at += take;
            remaining -= take;
            if remaining <= 1e-3 {
                drawing = !drawing;
                remaining = if drawing { on } else { off };
            }
        }
    }
}

/// 占位并绘制一个图标，尺寸是逻辑像素，对应样式表里的 .ico 宽高。
pub(crate) fn show(ui: &mut egui::Ui, size: f32, name: &str, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint(ui.painter(), rect, name, color);
    response
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_tree_kind_icons_all_paint() {
        // 场景树的十个类型图标都要能被绘制器识别；触发区带虚线矩形，走虚线描边路径。
        let ctx = egui::Context::default();
        let mut painted = Vec::new();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                for name in ["立方体", "角色", "钥匙", "门", "检查点", "相机", "组件包", "坡道", "触发区", "出口"] {
                    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(13., 13.));
                    if paint(ui.painter(), rect, name, Color32::WHITE) {
                        painted.push(name);
                    }
                }
            })
        })
        .drop_without_applying_deltas();
        assert_eq!(painted.len(), 10, "未识别的图标：{painted:?}");
    }
}
