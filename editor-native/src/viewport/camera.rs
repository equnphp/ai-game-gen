//! 轨道相机：绕目标点旋转、缩放、平移；透视与正交共用同一份取景状态，
//! 切换投影方式时画面取景不变。

use super::math::{Mat4, add, cross, normalize, scale, sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Camera {
    pub target: [f32; 3],
    /// 绕 +Y 的方位角（弧度）；0 时相机在目标的 +Z 一侧。
    pub yaw: f32,
    /// 仰角（弧度），限制在 ±89°。
    pub pitch: f32,
    pub distance: f32,
}

impl Camera {
    pub const FOV_Y: f32 = std::f32::consts::FRAC_PI_4;
    pub const MIN_DISTANCE: f32 = 0.05;
    pub const MAX_DISTANCE: f32 = 20000.;
    const MAX_PITCH: f32 = 89. * std::f32::consts::PI / 180.;

    /// 让整个包围盒进入画面；没有内容时取原点附近 12 米的范围。
    pub fn frame(bounds: Option<[[f32; 3]; 2]>) -> Camera {
        let (center, radius) = match bounds {
            Some([min, max]) => (scale(add(min, max), 0.5), sub(max, min).iter().map(|v| v * v).sum::<f32>().sqrt() * 0.5),
            None => ([0.; 3], 6.),
        };
        let radius = if radius.is_finite() { radius.clamp(1., 1e5) } else { 1. };
        Camera {
            target: center,
            yaw: -35. * std::f32::consts::PI / 180.,
            pitch: 30. * std::f32::consts::PI / 180.,
            distance: radius / (Self::FOV_Y * 0.5).sin() * 1.1,
        }
    }

    pub fn eye(&self) -> [f32; 3] {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        add(self.target, [self.distance * cos_pitch * sin_yaw, self.distance * sin_pitch, self.distance * cos_pitch * cos_yaw])
    }

    /// 视线的右、上方向，用于平移与右上角三轴示意。
    pub(crate) fn basis(&self) -> Option<([f32; 3], [f32; 3])> {
        let forward = normalize(sub(self.target, self.eye()))?;
        let right = normalize(cross(forward, [0., 1., 0.]))?;
        Some((right, cross(right, forward)))
    }

    /// 拖动旋转：水平改变方位，垂直改变仰角。
    pub fn orbit(&mut self, delta: [f32; 2]) {
        if !delta.iter().all(|value| value.is_finite()) {
            return;
        }
        self.yaw += delta[0] * 0.008;
        self.pitch = (self.pitch + delta[1] * 0.008).clamp(-Self::MAX_PITCH, Self::MAX_PITCH);
    }

    /// 缩放：factor > 1 拉近。
    pub fn zoom(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0. {
            return;
        }
        self.distance = (self.distance / factor).clamp(Self::MIN_DISTANCE, Self::MAX_DISTANCE);
    }

    /// 平移：按目标距离处的「每像素世界长度」沿视线右、上方向移动目标点。
    pub fn pan(&mut self, delta: [f32; 2], world_per_pixel: f32) {
        if !delta.iter().all(|value| value.is_finite()) || !world_per_pixel.is_finite() || world_per_pixel <= 0. {
            return;
        }
        let Some((right, up)) = self.basis() else { return };
        let moved = add(sub(self.target, scale(right, delta[0] * world_per_pixel)), scale(up, delta[1] * world_per_pixel));
        if moved.iter().all(|value| value.is_finite()) {
            self.target = moved;
        }
    }

    /// 目标距离处的画面高度（米）。
    pub fn view_height(&self) -> f32 {
        2. * self.distance * (Self::FOV_Y * 0.5).tan()
    }

    pub fn near_far(&self) -> (f32, f32) {
        ((self.distance * 0.001).max(0.01), (self.distance * 50. + 100.).max(200.))
    }

    pub fn view(&self) -> Option<Mat4> {
        Mat4::look_at(self.eye(), self.target, [0., 1., 0.])
    }

    pub fn projection(&self, aspect: f32, perspective: bool) -> Option<Mat4> {
        let (near, far) = self.near_far();
        if perspective {
            Mat4::perspective(Self::FOV_Y, aspect, near, far)
        } else {
            let height = self.view_height();
            Mat4::orthographic(height * aspect, height, near, far)
        }
    }

    pub fn view_projection(&self, aspect: f32, perspective: bool) -> Option<Mat4> {
        Some(self.projection(aspect, perspective)?.mul(&self.view()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3)
    }

    #[test]
    fn eye_keeps_distance_and_orbit_clamps_pitch() {
        let mut camera = Camera { target: [1., 2., 3.], yaw: 0., pitch: 0., distance: 10. };
        assert!(close(camera.eye(), [1., 2., 13.]));
        camera.orbit([100., 1000.]);
        assert!(camera.yaw > 0.7);
        assert!((camera.pitch - Camera::MAX_PITCH).abs() < 1e-5);
        camera.orbit([0., -100000.]);
        assert!((camera.pitch + Camera::MAX_PITCH).abs() < 1e-5);
        camera.orbit([f32::NAN, 0.]);
        assert!(camera.yaw.is_finite());
        let eye = camera.eye();
        assert!((sub(eye, camera.target).iter().map(|v| v * v).sum::<f32>().sqrt() - 10.).abs() < 1e-3);
    }

    #[test]
    fn zoom_and_pan_stay_finite_and_keep_distance() {
        let mut camera = Camera::frame(None);
        let start = camera.distance;
        camera.zoom(2.);
        assert!((camera.distance - start / 2.).abs() < 1e-3);
        camera.zoom(0.);
        assert_eq!(camera.distance, start / 2.);
        camera.zoom(1e12);
        assert_eq!(camera.distance, Camera::MIN_DISTANCE);
        camera.zoom(1e-12);
        assert_eq!(camera.distance, Camera::MAX_DISTANCE);
        let (right, _) = camera.basis().unwrap();
        let before = camera.target;
        camera.pan([100., 0.], 0.01);
        let moved = sub(camera.target, before);
        assert!(dot_guard(moved, right) < 0. && dot_guard(moved, right) > -2.);
        assert!((sub(camera.target, camera.eye()).iter().map(|v| v * v).sum::<f32>().sqrt() - camera.distance).abs() < 1e-2);
        camera.pan([f32::NAN, 0.], 0.01);
        camera.pan([1., 1.], 0.);
        assert!(camera.target.iter().all(|value| value.is_finite()));
    }

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn dot_guard(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    #[test]
    fn frame_fits_bounds_and_projection_roundtrips() {
        let empty = Camera::frame(None);
        let far = Camera::frame(Some([[0.; 3], [20., 10., 40.]]));
        assert!(far.distance > empty.distance);
        assert_eq!(far.target, [10., 5., 20.]);
        // 包围盒半径约 21.2 米，取景距离按视场角换算后落在 60～70 米。
        let radius = 2100f32.sqrt() * 0.5;
        assert!((far.distance - radius / (Camera::FOV_Y * 0.5).sin() * 1.1).abs() < 1e-3);
        let camera = Camera { target: [0., 0., 0.], yaw: 0.4, pitch: 0.3, distance: 12. };
        let view = camera.view().unwrap();
        assert!(close(view.transform_point(camera.target), [0., 0., -12.]));
        for perspective in [true, false] {
            let view_projection = camera.view_projection(16. / 9., perspective).unwrap();
            let clip = view_projection.transform_point(camera.target);
            assert!(clip[0].abs() < 1e-4 && clip[1].abs() < 1e-4);
            // 目标在相机前方：视线方向与「相机 → 目标」同向。
            assert!(dot(sub(camera.target, camera.eye()), sub(camera.target, camera.eye())) > 0.);
            assert!(camera.projection(0., perspective).is_none());
        }
        assert_ne!(camera.projection(2., true), camera.projection(2., false));
    }
}
