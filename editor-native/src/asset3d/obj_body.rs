//! OBJ 网格文本解析（人体自动绑定的几何来源，由父模块 skin.rs 以 #[path] 内联引用）。
//! 仅用标准库、纯内存解析。边界：不打开任何外部文件（mtllib 等行只忽略文本本身）、
//! 不执行任何命令，不做任何缩放/翻转/轴向变换，原样保留坐标朝向与比例。
//! 支持 v / vt / vn、正负索引与 f v、v/t、v//n、v/t/n 角点，面限三角形与四边形；
//! 行尾 # 注释直接截断；悬空斜线（v/、v/t/、v//）拒绝；纹理索引按 vt 计数校验
//! （0 与越界拒绝）后随 UV 一并丢弃（接口不携带 UV）。
//! indices 为单一索引表同指 positions 与 normals（顶点共享，四边形扇形三角化）。
//! 同一顶点出现不同法线时不覆盖既有绑定：按 (v, n) 拆点复用，原 v 行位置序号
//! 保持不变、拆点槽位追加尾部；负索引始终针对原 v 行计数，不受拆点影响；
//! 明示法线与隐式（面积加权）法线混用时各自独立成槽，互不覆盖。
//! 上限与父模块 skin 对齐：源码 32MiB、拆分后总顶点 200000、1200000 索引；
//! 超限、非有限数值、坏索引与退化输入（零面积面、零长度法线、孤立槽位）整体拒绝。

use std::collections::HashMap;

const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;
const MAX_VERTICES: usize = 200_000;
const MAX_INDICES: usize = 1_200_000;

/// 解析产物：单一索引表，indices 的每个值同指向 positions 与 normals。
#[derive(Clone, Debug)]
pub(super) struct Geometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

/// OBJ 索引解析：1 起、负数自当前数量回数、0 或越界为坏索引。
fn resolve_index(token: &str, count: usize) -> Result<usize, &'static str> {
    let i: i64 = token.parse().map_err(|_| "OBJ_FACE")?;
    let zero = if i > 0 { i - 1 } else { count as i64 + i };
    if zero < 0 || zero >= count as i64 {
        return Err("OBJ_INDEX");
    }
    Ok(zero as usize)
}

/// 角点标记 v、v/t、v//n、v/t/n → (原顶点下标, 可选法线下标)。
/// 用 split 迭代器逐段处理，不做 Vec 收集分配；悬空斜线（v/、v/t/、v//）
/// 与分段多于三个均拒绝；纹理下标按 vt 计数校验（0/越界拒绝）后丢弃。
fn corner(
    token: &str,
    vcount: usize,
    tcount: usize,
    ncount: usize,
) -> Result<(usize, Option<usize>), &'static str> {
    if token.ends_with('/') {
        return Err("OBJ_FACE");
    }
    let mut parts = token.split('/');
    let v = resolve_index(parts.next().unwrap_or(""), vcount)?;
    let mut n = None;
    if let Some(t) = parts.next() {
        if !t.is_empty() {
            resolve_index(t, tcount)?;
        }
        if let Some(s) = parts.next() {
            if !s.is_empty() {
                n = Some(resolve_index(s, ncount)?);
            }
        }
    }
    if parts.next().is_some() {
        return Err("OBJ_FACE");
    }
    Ok((v, n))
}

/// 角点 (原顶点下标 v, 可选法线下标 n) → 输出槽位。
/// 原槽位复用条件：隐式角点要求槽位未被显式法线占用；显式角点要求槽位空闲
/// 或已绑定同一法线。冲突时按 (v, n) 查拆点表：命中即复用，未命中则复制
/// 位置追加尾部新槽位；拆分后总顶点数（原 v 行 + 拆点）同受 MAX_VERTICES 限制。
fn bind_slot(
    v: usize,
    n: Option<usize>,
    vlines: &[[f32; 3]],
    total: usize,
    slot_normal: &mut Vec<Option<u32>>,
    slot_implicit: &mut Vec<bool>,
    split_pos: &mut Vec<[f32; 3]>,
    acc: &mut Vec<[f64; 3]>,
    split_map: &mut HashMap<(usize, Option<u32>), usize>,
) -> Result<usize, &'static str> {
    let reusable = match n {
        // 隐式角点：槽位无显式绑定即共用（含已被隐式使用的槽位）
        None => slot_normal[v].is_none(),
        // 显式角点：同绑定复用；槽位完全空闲则直接绑定；否则拆点
        Some(ni) => {
            slot_normal[v] == Some(ni as u32) || (slot_normal[v].is_none() && !slot_implicit[v])
        }
    };
    if reusable {
        match n {
            Some(ni) => slot_normal[v] = Some(ni as u32),
            None => slot_implicit[v] = true,
        }
        return Ok(v);
    }
    let key = (v, n.map(|i| i as u32));
    if let Some(&slot) = split_map.get(&key) {
        return Ok(slot);
    }
    if total + split_pos.len() >= MAX_VERTICES {
        return Err("OBJ_LIMIT_VERTICES");
    }
    let slot = total + split_pos.len();
    split_pos.push(vlines[v]);
    acc.push([0.; 3]);
    slot_normal.push(n.map(|i| i as u32));
    slot_implicit.push(false);
    split_map.insert(key, slot);
    Ok(slot)
}

/// 单个数值字段：缺失或格式错误返回 bad，NaN/Inf 统一为 OBJ_NON_FINITE。
fn finite_f32(token: Option<&str>, bad: &'static str) -> Result<f32, &'static str> {
    let v: f32 = token.ok_or(bad)?.parse().map_err(|_| bad)?;
    if v.is_finite() {
        Ok(v)
    } else {
        Err("OBJ_NON_FINITE")
    }
}

pub(super) fn parse(src: &str) -> Result<Geometry, &'static str> {
    if src.len() > MAX_SOURCE_BYTES {
        return Err("OBJ_LIMIT_SOURCE");
    }
    // 兼容带 BOM 的导出文件：剥离后按普通文本逐行处理。
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    // vlines：原始 v 行表，下标即原位置序号（正负索引与拆点均以此为基准）。
    let mut vlines: Vec<[f32; 3]> = Vec::new();
    let mut normal_table: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    // UV 不保留，仅记录 vt 条数用于角点纹理索引的范围校验。
    let mut tex_count: usize = 0;
    // 以下均按输出槽位（原槽位 + 拆点槽位）组织，长度始终一致。
    // acc：面积加权法线累加器（f64 累加），叉积同时用于退化面判定；
    // slot_normal：槽位的显式法线绑定；slot_implicit：槽位是否已被隐式角点占用；
    // split_pos：拆点复制出的位置；split_map：(原顶点, 法线键) → 拆点槽位。
    let mut acc: Vec<[f64; 3]> = Vec::new();
    let mut slot_normal: Vec<Option<u32>> = Vec::new();
    let mut slot_implicit: Vec<bool> = Vec::new();
    let mut split_pos: Vec<[f32; 3]> = Vec::new();
    let mut split_map: HashMap<(usize, Option<u32>), usize> = HashMap::new();

    // 允许 v 与 f 交错。预留原位置编号，拆点只能写入整张原表之后，负索引仍相对当前行。
    let total = src
        .lines()
        .filter(|line| line.split_ascii_whitespace().next() == Some("v"))
        .count();
    if total > MAX_VERTICES {
        return Err("OBJ_LIMIT_VERTICES");
    }
    acc.resize(total, [0.; 3]);
    slot_normal.resize(total, None);
    slot_implicit.resize(total, false);
    for line in src.lines() {
        // 按 # 截断行尾注释（OBJ 无引号语法，直接截断安全），再判空行。
        let body = line.split('#').next().unwrap_or("").trim();
        if body.is_empty() {
            continue;
        }
        let mut fields = body.split_whitespace();
        match fields.next().unwrap_or("") {
            "v" => {
                // 位置必需 xyz；OBJ 的第 4 列 w 不影响 xyz，多余列忽略。
                let x = finite_f32(fields.next(), "OBJ_VERTEX")?;
                let y = finite_f32(fields.next(), "OBJ_VERTEX")?;
                let z = finite_f32(fields.next(), "OBJ_VERTEX")?;
                if vlines.len() >= total {
                    return Err("OBJ_LIMIT_VERTICES");
                }
                vlines.push([x, y, z]);
            }
            "vt" => {
                // 至少一列且为有限数，最多校验 3 列后丢弃，并记录条数。
                finite_f32(fields.next(), "OBJ_TEXCOORD")?;
                for extra in fields.by_ref().take(2) {
                    finite_f32(Some(extra), "OBJ_TEXCOORD")?;
                }
                tex_count += 1;
            }
            "vn" => {
                // 法线必需 xyz 且有限；以 f64 归一化入库，零向量视为退化拒绝。
                let x = finite_f32(fields.next(), "OBJ_NORMAL")?;
                let y = finite_f32(fields.next(), "OBJ_NORMAL")?;
                let z = finite_f32(fields.next(), "OBJ_NORMAL")?;
                if normal_table.len() >= MAX_VERTICES {
                    return Err("OBJ_LIMIT_NORMALS");
                }
                let (x, y, z) = (f64::from(x), f64::from(y), f64::from(z));
                let len = (x * x + y * y + z * z).sqrt();
                if len == 0. {
                    return Err("OBJ_DEGENERATE_NORMAL");
                }
                normal_table.push([(x / len) as f32, (y / len) as f32, (z / len) as f32]);
            }
            "f" => {
                // 仅接受 3~4 个角点（三角形/四边形）；索引流式解析，
                // 正负索引均针对原 v 行计数（OBJ 流式约定：先定义后引用）。
                let mut corners = [0usize; 4];
                let mut count = 0usize;
                for token in fields {
                    if count == 4 {
                        return Err("OBJ_FACE");
                    }
                    let (v, n) = corner(token, vlines.len(), tex_count, normal_table.len())?;
                    corners[count] = bind_slot(
                        v,
                        n,
                        &vlines,
                        total,
                        &mut slot_normal,
                        &mut slot_implicit,
                        &mut split_pos,
                        &mut acc,
                        &mut split_map,
                    )?;
                    count += 1;
                }
                if count < 3 {
                    return Err("OBJ_FACE");
                }
                for t in [[0usize, 1, 2], [0, 2, 3]].iter().take(count - 2) {
                    if indices.len() + 3 > MAX_INDICES {
                        return Err("OBJ_LIMIT_INDICES");
                    }
                    let (a, b, c) = (corners[t[0]], corners[t[1]], corners[t[2]]);
                    let pos = |slot: usize| {
                        if slot < total {
                            vlines[slot]
                        } else {
                            split_pos[slot - total]
                        }
                    };
                    let (pa, pb, pc) = (pos(a), pos(b), pos(c));
                    // 叉积（f64，模长=2×面积）：零向量即零面积退化面，拒绝；
                    // 否则把该叉积加到三角形三个槽位，作面积加权累加。
                    let u = [
                        f64::from(pb[0]) - f64::from(pa[0]),
                        f64::from(pb[1]) - f64::from(pa[1]),
                        f64::from(pb[2]) - f64::from(pa[2]),
                    ];
                    let w = [
                        f64::from(pc[0]) - f64::from(pa[0]),
                        f64::from(pc[1]) - f64::from(pa[1]),
                        f64::from(pc[2]) - f64::from(pa[2]),
                    ];
                    let cr = [
                        u[1] * w[2] - u[2] * w[1],
                        u[2] * w[0] - u[0] * w[2],
                        u[0] * w[1] - u[1] * w[0],
                    ];
                    if cr == [0., 0., 0.] {
                        return Err("OBJ_DEGENERATE_FACE");
                    }
                    for (s, x) in acc[a].iter_mut().zip(cr) {
                        *s += x;
                    }
                    for (s, x) in acc[b].iter_mut().zip(cr) {
                        *s += x;
                    }
                    for (s, x) in acc[c].iter_mut().zip(cr) {
                        *s += x;
                    }
                    indices.push(a as u32);
                    indices.push(b as u32);
                    indices.push(c as u32);
                }
            }
            // 其余关键字（mtllib/usemtl/g/s/o/l/p 等）只消费本行文本后忽略：
            // 不读取任何外部文件、不执行任何命令。
            _ => {}
        }
    }

    // 空网格无法进入绑定流水线，整体拒绝。
    if vlines.len() != total {
        return Err("OBJ_VERTEX");
    }
    if vlines.is_empty() {
        return Err("OBJ_EMPTY");
    }
    // 输出装配：原 v 行在前（位置序号不变），拆点槽位追加在后；
    // 法线按槽位合成：显式绑定取归一化表值，隐式槽位取面积加权值；
    // 零向量（未被任何面引用的槽位）视为退化拒绝。
    let mut positions = vlines;
    positions.append(&mut split_pos);
    let mut normals = Vec::with_capacity(slot_normal.len());
    for (n, s) in slot_normal.iter().zip(&acc) {
        let value = match *n {
            Some(ni) => normal_table[ni as usize],
            None => {
                let [x, y, z] = *s;
                let len = (x * x + y * y + z * z).sqrt();
                if len == 0. {
                    return Err("OBJ_ORPHAN_VERTEX");
                }
                [(x / len) as f32, (y / len) as f32, (z / len) as f32]
            }
        };
        normals.push(value);
    }
    Ok(Geometry {
        positions,
        normals,
        indices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // 共享一条边的两个三角形：顶点共享（索引复用原表）、原坐标原样保留、
    // 行尾 # 注释截断、负索引自当前 v 行末尾回数（-4→0、-2→2、-1→3），
    // 无 vn 时按面积加权得到 +Z 单位法线。
    #[test]
    fn triangles_share_vertices_with_area_normals() {
        let src = "# 平面双三角形\nv 0 0 0\nv 1 0 0 # x 单位向量\nv 1 1 0\nv 0 1 0\nf 1 2 3\nf -4 -2 -1\n";
        let g = parse(src).unwrap();
        assert_eq!(
            g.positions,
            vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]]
        );
        assert_eq!(g.indices, vec![0, 1, 2, 0, 2, 3]);
        assert_eq!(g.normals, vec![[0., 0., 1.]; 4]);
    }

    // 四边形（顶点顺序 4 3 2 1）+ 真实 vt 表 + v/t/n 角点：材质/分组行只忽略
    // 不读文件（mtllib 不触发 IO）；纹理索引按 vt 计数校验后丢弃；
    // 扇形三角化为 (3,2,1)(3,1,0)；显式法线归一化生效，负坐标原样保留。
    #[test]
    fn quad_with_texcoords_and_explicit_normals() {
        let src = "mtllib body.mtl\ng torso\nv -1 0 0\nv 1 0 0\nv 1 2 0\nv -1 2 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 2\nvn 0 0 3\nusemtl skin\ns off\nf 4/4/2 3/3/2 2/2/1 1/1/1\n";
        let g = parse(src).unwrap();
        assert_eq!(g.positions[0], [-1., 0., 0.]); // 负坐标原样保留，不翻转
        assert_eq!(g.indices, vec![3, 2, 1, 3, 1, 0]);
        assert_eq!(g.normals, vec![[0., 0., 1.]; 4]);
    }

    // 文件已有 vn 但角点未引用法线（v/t 形式）：该顶点回退为面积加权法线。
    #[test]
    fn texcoord_only_corners_fall_back_to_area_normals() {
        let src = "v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvn 0 1 0\nf 1/1 2/1 3/1\n";
        let g = parse(src).unwrap();
        assert_eq!(g.normals, vec![[0., 0., 1.]; 3]);
    }

    // 三角形共顶点出现不同法线：按 (v, n) 拆点复用且不覆盖既有绑定；
    // 原 v 行位置序号保持在前（0..3 不变），拆点槽位追加尾部；
    // 负索引始终针对原 v 行计数——若按拆点后总数回数，第三面的 -1 将越界；
    // 显式（1//1 与 1//2）与隐式（第三面的裸角点）混用时各自独立成槽。
    #[test]
    fn split_vertices_on_conflicting_normals() {
        let src = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nvn 1 0 0\nvn 0 1 0\n\
                   f 1//1 2//1 3//1\nf 1//2 4//2 2//1\nf -4 -2 -1\nf 1//2 2//1 4//2\n";
        let g = parse(src).unwrap();
        assert_eq!(
            g.positions,
            vec![
                [0., 0., 0.], // 1 号原位
                [1., 0., 0.], // 2 号原位
                [0., 1., 0.], // 3 号原位
                [0., 0., 1.], // 4 号原位
                [0., 0., 0.], // 拆点：1 号配 n2（复用于第四面）
                [0., 0., 0.], // 拆点：1 号隐式
                [0., 1., 0.], // 拆点：3 号隐式
                [0., 0., 1.], // 拆点：4 号隐式
            ]
        );
        assert_eq!(g.indices, vec![0, 1, 2, 4, 3, 1, 5, 6, 7, 4, 1, 3]);
        // 槽位 0 保持 n1 未被 n2 覆盖；槽位 4 为 (1 号, n2) 拆点；
        // 隐式拆点槽位 5、7 取各自三角形的面积加权法线。
        assert_eq!(g.normals[0], [1., 0., 0.]);
        assert_eq!(g.normals[4], [0., 1., 0.]);
        assert_eq!(g.normals[5], [1., 0., 0.]);
        assert_eq!(g.normals[7], [1., 0., 0.]);
    }

    // 坏索引整体拒绝：顶点越界与 0 号（OBJ 索引自 1 起）、纹理索引 0/越界
    // （按 vt 计数校验）、悬空斜线（v/、v/t/、v//）。
    #[test]
    fn bad_indices_rejected() {
        let head = "v 0 0 0\nv 1 0 0\nv 0 1 0\n";
        assert_eq!(parse(&format!("{head}f 1 2 4\n")).unwrap_err(), "OBJ_INDEX");
        assert_eq!(parse(&format!("{head}f 0 1 2\n")).unwrap_err(), "OBJ_INDEX");
        let vt1 = format!("{head}vt 0 0\n");
        assert_eq!(
            parse(&format!("{vt1}f 1/0 2/1 3/1\n")).unwrap_err(),
            "OBJ_INDEX"
        );
        assert_eq!(
            parse(&format!("{vt1}f 1/2 2/1 3/1\n")).unwrap_err(),
            "OBJ_INDEX"
        );
        assert_eq!(parse(&format!("{vt1}f 1/ 2 3\n")).unwrap_err(), "OBJ_FACE");
        assert_eq!(
            parse(&format!("{vt1}f 1/1/ 2 3\n")).unwrap_err(),
            "OBJ_FACE"
        );
        assert_eq!(parse(&format!("{vt1}f 1// 2 3\n")).unwrap_err(), "OBJ_FACE");
    }

    // 非有限数值与退化输入拒绝：nan 位置、共线零面积面。
    #[test]
    fn non_finite_and_degenerate_rejected() {
        assert_eq!(
            parse("v nan 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap_err(),
            "OBJ_NON_FINITE"
        );
        assert_eq!(
            parse("v 0 0 0\nv 1 0 0\nv 2 0 0\nf 1 2 3\n").unwrap_err(),
            "OBJ_DEGENERATE_FACE"
        );
    }

    // 空输入与顶点超限拒绝：上限与父模块 skin 对齐（200000 顶点）。
    #[test]
    fn empty_and_vertex_limit_rejected() {
        assert_eq!(parse("").unwrap_err(), "OBJ_EMPTY");
        let mut src = String::new();
        for _ in 0..=MAX_VERTICES {
            src.push_str("v 0 0 0\n");
        }
        assert_eq!(parse(&src).unwrap_err(), "OBJ_LIMIT_VERTICES");
    }

    // 拆点同样计入顶点上限：3 个原顶点配 66667 个法线键，每面新增 3 个拆点，
    // 第 199998 次拆点时总数达 200000 上限，整体拒绝。
    #[test]
    fn split_vertex_limit_rejected() {
        let mut src = String::from("v 0 0 0\nv 1 0 0\nv 0 1 0\n");
        for _ in 0..66_667 {
            src.push_str("vn 0 0 1\n");
        }
        for i in 1..=66_667 {
            src.push_str(&format!("f 1//{i} 2//{i} 3//{i}\n"));
        }
        assert_eq!(parse(&src).unwrap_err(), "OBJ_LIMIT_VERTICES");
    }
}

#[test]
fn late_positions_do_not_collide_with_split_indices() {
    let src = "v 0 0 0\nv 1 0 0\nv 0 1 0\nvn 0 0 1\nvn 0 0 -1\nf 1//1 2//1 3//1\nf 1//2 3//2 2//2\nv 1 1 0\nf -1//1 3//1 2//1\n";
    let g = parse(src).unwrap();
    assert_eq!(g.positions[3], [1., 1., 0.]);
    assert_eq!(g.indices, [0, 1, 2, 4, 5, 6, 3, 2, 1]);
}
