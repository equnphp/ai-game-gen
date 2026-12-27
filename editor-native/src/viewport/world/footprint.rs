//! 随机地物的实体尺寸由碰撞与绘制共用；外墙不属于随机障碍。
use super::{
    data::Spec,
    sim::{self, Cell},
    terrain,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Footprint {
    pub rock: bool,
    /// 未旋转盒体在 X、Z 方向的半尺寸，单位米。
    pub half: [f32; 2],
    /// 绕世界 Y 轴的旋转，单位弧度。
    pub yaw: f32,
    /// 盒体全高与中心离地高度，单位米。
    pub height: f32,
    pub lift: f32,
}

/// 返回内部障碍的岩石或树干，格外及边缘外墙不作为随机障碍。
pub(super) fn at(w: &Spec, cell: Cell) -> Option<Footprint> {
    let (x, z) = cell;
    // 先做无符号边界检查，避免对 i32::MIN 取绝对值。
    if !sim::valid(w, cell)
        || x.unsigned_abs() == u32::from(w.radius)
        || z.unsigned_abs() == u32::from(w.radius)
        || !sim::obstacle(w, x, z)
    {
        return None;
    }
    let [n, t, q] = terrain::scatter(w.seed, x, z, 1);
    if n < 0.28 {
        Some(Footprint {
            rock: true,
            half: [0.96 * 0.5, 0.86 * 0.5],
            yaw: t * 0.55,
            height: 0.85 + q * 0.53,
            lift: 0.22,
        })
    } else {
        Some(Footprint {
            rock: false,
            half: [0.32 * 0.5, 0.32 * 0.5],
            yaw: n,
            height: 1.18,
            lift: 0.38,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::data::{View, fixture};
    use super::*;

    #[test]
    fn same_seed_matches_render_geometry_across_views() {
        let mut spec = fixture();
        spec.radius = 32;
        let mut rock = 0;
        let mut tree = 0;
        for x in -31..=31 {
            for z in -31..=31 {
                spec.view = View::Flat;
                let result = at(&spec, (x, z));
                spec.view = View::Iso;
                assert_eq!(at(&spec, (x, z)), result);
                spec.view = View::Third;
                assert_eq!(at(&spec, (x, z)), result);
                assert_eq!(result.is_some(), sim::obstacle(&spec, x, z));
                if let Some(shape) = result {
                    let [n, t, q] = terrain::scatter(spec.seed, x, z, 1);
                    if n < 0.28 {
                        rock += 1;
                        assert_eq!(
                            shape,
                            Footprint {
                                rock: true,
                                half: [0.48, 0.43],
                                yaw: t * 0.55,
                                height: 0.85 + q * 0.53,
                                lift: 0.22
                            }
                        );
                    } else {
                        tree += 1;
                        assert_eq!(
                            shape,
                            Footprint {
                                rock: false,
                                half: [0.16, 0.16],
                                yaw: n,
                                height: 1.18,
                                lift: 0.38
                            }
                        );
                    }
                }
            }
        }
        assert!(rock > 0 && tree > 0);
    }

    #[test]
    fn walls_outside_world_and_extreme_cells_are_not_footprints() {
        let mut spec = fixture();
        spec.radius = 16;
        for n in -16..=16 {
            for cell in [(-16, n), (16, n), (n, -16), (n, 16)] {
                assert_eq!(at(&spec, cell), None);
            }
        }
        for cell in [
            (17, 0),
            (-17, 0),
            (0, 17),
            (0, -17),
            (i32::MIN, 0),
            (0, i32::MIN),
        ] {
            assert_eq!(at(&spec, cell), None);
        }
        for cell in [(0, 0), (2, 2), (1, 8), (8, 1)] {
            assert_eq!(at(&spec, cell), None);
        }
    }
}
