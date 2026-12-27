//! 单区运行期路线代价；几何通行与格子是否阻挡由调用方另行核对。
use super::{Error, Point};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TravelCost {
    Shortest,
    Economic(EconomicCost),
}

// 公共枚举载荷不暴露构造字段，确保所有经济策略都经过尺寸和正倍率校验。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EconomicCost {
    grid: Arc<CostGrid>,
}

#[derive(Debug, PartialEq, Eq)]
struct CostGrid {
    width: usize,
    height: usize,
    cells: Box<[u16]>,
    minimum: u16,
    maximum: u16,
}

fn dimensions(width: usize, height: usize) -> Result<usize, Error> {
    if !(1..=128).contains(&width) || !(1..=128).contains(&height) {
        return Err(Error::InvalidInput);
    }
    width.checked_mul(height).ok_or(Error::InvalidInput)
}

impl TravelCost {
    /// 复制已校验的行主序倍率；包含阻挡格在内，所有格子均须为正。
    pub fn economic(width: usize, height: usize, cells: &[u16]) -> Result<Self, Error> {
        let count = dimensions(width, height)?;
        if cells.len() != count {
            return Err(Error::InvalidInput);
        }
        let minimum = *cells.iter().min().ok_or(Error::InvalidInput)?;
        let maximum = *cells.iter().max().ok_or(Error::InvalidInput)?;
        if minimum == 0 || maximum > 1000 {
            return Err(Error::InvalidInput);
        }
        Ok(Self::Economic(EconomicCost {
            grid: Arc::new(CostGrid {
                width,
                height,
                cells: cells.into(),
                minimum,
                maximum,
            }),
        }))
    }

    /// 策略只能用于构造时的地图尺寸，不能以相同格数替代相同宽高。
    pub(super) fn validate(&self, width: usize, height: usize) -> Result<(), Error> {
        dimensions(width, height)?;
        if let Self::Economic(cost) = self {
            if cost.grid.width != width || cost.grid.height != height {
                return Err(Error::InvalidInput);
            }
        }
        Ok(())
    }

    /// 以实际落入目标格的倍率计费；超出整数范围时拒绝截断。
    pub(super) fn step(&self, destination: usize, base: u32) -> Result<u32, Error> {
        match self {
            Self::Shortest => Ok(base),
            Self::Economic(cost) => {
                let multiplier = cost
                    .grid
                    .cells
                    .get(destination)
                    .ok_or(Error::InvalidInput)?;
                base.checked_mul(u32::from(*multiplier))
                    .ok_or(Error::Limited)
            }
        }
    }

    /// 返回可用于路线估价的全图倍率下界。
    pub(super) fn lower_bound(&self) -> u32 {
        match self {
            Self::Shortest => 1,
            Self::Economic(cost) => u32::from(cost.grid.minimum),
        }
    }

    /// 接入线按实际穿越的格段积分，整条线只在最后向上取整。
    pub(super) fn connector(&self, from: Point, to: Point) -> Result<u32, Error> {
        if from
            .iter()
            .chain(to.iter())
            .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(Error::InvalidInput);
        }
        // 固定计算方向，让同一线段反向求值时的浮点运算次序完全相同。
        let (a, b) = if from[0] > to[0] || (from[0] == to[0] && from[1] > to[1]) {
            (to, from)
        } else {
            (from, to)
        };
        let delta = [b[0] - a[0], b[1] - a[1]];
        let length = delta[0].hypot(delta[1]);
        if !length.is_finite() {
            return Err(Error::Limited);
        }
        let Self::Economic(cost) = self else {
            return rounded_units(length);
        };
        let grid = &cost.grid;
        let limits = [grid.width as f64 * 1000., grid.height as f64 * 1000.];
        if (0..2).any(|axis| a[axis] >= limits[axis] || b[axis] >= limits[axis]) {
            return Err(Error::InvalidInput);
        }
        if length == 0. || (grid.minimum == 1 && grid.maximum == 1) {
            // 全 1 时使用与最短策略相同的运算，不能因分段误差多收一单位。
            return rounded_units(length);
        }
        let mut cuts = vec![0., 1.];
        for (axis, count) in [(0, grid.width), (1, grid.height)] {
            if delta[axis] == 0. {
                continue;
            }
            for line in 1..count {
                let t = (line as f64 * 1000. - a[axis]) / delta[axis];
                if t > 0. && t < 1. {
                    cuts.push(t);
                }
            }
        }
        cuts.sort_unstable_by(f64::total_cmp);
        cuts.dedup();
        let (mut weighted, mut correction) = (0., 0.);
        for pair in cuts.windows(2) {
            let midpoint = pair[0] + (pair[1] - pair[0]) * 0.5;
            let x = ((a[0] + delta[0] * midpoint) / 1000.).floor() as usize;
            let y = ((a[1] + delta[1] * midpoint) / 1000.).floor() as usize;
            let index = y
                .checked_mul(grid.width)
                .and_then(|v| v.checked_add(x))
                .ok_or(Error::InvalidInput)?;
            if x >= grid.width || y >= grid.height {
                return Err(Error::InvalidInput);
            }
            let part = length * (pair[1] - pair[0]) * f64::from(grid.cells[index]);
            // 补偿累计误差，格段由半开格的中点确定；格线上行走归右侧或上侧。
            let term = part - correction;
            let next = weighted + term;
            correction = (next - weighted) - term;
            weighted = next;
        }
        rounded_units(weighted)
    }
}

fn rounded_units(distance: f64) -> Result<u32, Error> {
    let units = (distance / 100.).ceil();
    if !units.is_finite() || units > u32::MAX as f64 {
        return Err(Error::Limited);
    }
    Ok(units as u32)
}

#[cfg(test)]
#[path = "travel_cost_tests.rs"]
mod tests;
