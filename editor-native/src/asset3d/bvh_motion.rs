//! 只读 BVH。逐词消费，不根据不可信帧数预分配大缓冲。通道顺序按文件选择，不写死 XYZ。
use super::Transform;
use crate::viewport::math::Quat;
type Result<T> = std::result::Result<T, &'static str>;
pub(super) struct Clip {
    pub names: Vec<String>,
    pub parents: Vec<Option<usize>>,
    pub offsets: Vec<[f32; 3]>,
    pub frames: Vec<Vec<Transform>>,
    pub frame_time: f32,
}
struct Parser<'a> {
    words: std::str::SplitAsciiWhitespace<'a>,
    clip: Clip,
    channels: Vec<Vec<usize>>,
}
impl<'a> Parser<'a> {
    fn word(&mut self) -> Result<&'a str> {
        self.words.next().ok_or("BVH_TRUNCATED")
    }
    fn expect(&mut self, w: &str) -> Result<()> {
        if self.word()? != w {
            return Err("BVH_TOKEN");
        }
        Ok(())
    }
    fn num(&mut self) -> Result<f32> {
        self.word()?
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && v.abs() <= 1e6)
            .ok_or("BVH_NUMBER")
    }
    fn offset(&mut self) -> Result<[f32; 3]> {
        self.expect("OFFSET")?;
        Ok([self.num()?, self.num()?, self.num()?])
    }
    fn read_joint(&mut self, parent: Option<usize>, depth: usize) -> Result<()> {
        let id = self.clip.names.len();
        if id >= 256 || depth > 64 {
            return Err("BVH_LIMIT");
        }
        let name = self.word()?;
        if name.len() > 192 || self.clip.names.iter().any(|x| x == name) {
            return Err("BVH_NAME");
        }
        self.clip.names.push(name.to_owned());
        self.clip.parents.push(parent);
        self.expect("{")?;
        let offset = self.offset()?;
        self.clip.offsets.push(offset);
        self.expect("CHANNELS")?;
        let n = match self.word()? {
            "3" => 3,
            "6" => 6,
            _ => return Err("BVH_CHANNELS"),
        };
        let mut channels = Vec::new();
        for _ in 0..n {
            let key = self.word()?;
            let i = [
                "Xposition",
                "Yposition",
                "Zposition",
                "Xrotation",
                "Yrotation",
                "Zrotation",
            ]
            .iter()
            .position(|&s| s == key)
            .ok_or("BVH_CHANNEL")?;
            if channels.contains(&i) || (n == 3 && i < 3) {
                return Err("BVH_CHANNEL");
            }
            channels.push(i);
        }
        self.channels.push(channels);
        let mut end = false;
        loop {
            match self.word()? {
                "}" => return Ok(()),
                "JOINT" if !end => self.read_joint(Some(id), depth + 1)?,
                "End" if !end => {
                    self.expect("Site")?;
                    self.expect("{")?;
                    self.offset()?;
                    self.expect("}")?;
                    end = true;
                }
                _ => return Err("BVH_HIERARCHY"),
            }
        }
    }
    fn read(mut self) -> Result<Clip> {
        self.expect("HIERARCHY")?;
        self.expect("ROOT")?;
        self.read_joint(None, 0)?;
        self.expect("MOTION")?;
        self.expect("Frames:")?;
        let count = self.word()?.parse::<usize>().map_err(|_| "BVH_COUNT")?;
        if !(1..=65536).contains(&count) || self.channels.len() * count > 500000 {
            return Err("BVH_LIMIT");
        }
        self.expect("Frame")?;
        self.expect("Time:")?;
        self.clip.frame_time = self.num()?;
        if self.clip.frame_time <= 0. {
            return Err("BVH_TIME");
        }
        for _ in 0..count {
            let mut frame = Vec::with_capacity(self.channels.len());
            for i in 0..self.channels.len() {
                let mut translation = self.clip.offsets[i];
                let mut q = Quat::IDENTITY;
                for k in 0..self.channels[i].len() {
                    let j = self.channels[i][k];
                    let v = self.num()?;
                    if j < 3 {
                        translation[j] += v
                    } else {
                        let mut axis = [0.; 3];
                        axis[j - 3] = 1.;
                        q = q.mul(Quat::from_axis_angle(axis, v.to_radians()));
                    }
                }
                let Quat { x, y, z, w } = q.normalized().ok_or("BVH_ROTATION")?;
                frame.push(Transform {
                    translation,
                    rotation: [x, y, z, w],
                });
            }
            self.clip.frames.push(frame);
        }
        if self.words.next().is_some() {
            return Err("BVH_TRAILING");
        }
        Ok(self.clip)
    }
}

pub(super) fn parse(text: &str) -> Result<Clip> {
    if text.len() > 16 << 20 {
        return Err("BVH_LIMIT");
    }
    Parser {
        words: text.trim_start_matches('\u{feff}').split_ascii_whitespace(),
        clip: Clip {
            names: vec![],
            parents: vec![],
            offsets: vec![],
            frames: vec![],
            frame_time: 0.,
        },
        channels: vec![],
    }
    .read()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channel_order_end_site_and_abnormal_inputs() {
        let raw = "HIERARCHY ROOT mixamorig:Hips { OFFSET 1 2 3 CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation End Site { OFFSET 0 2 0 } } MOTION Frames: 1 Frame Time: 0.01 2 4 -3 90 90 0";
        let clip = parse(raw).unwrap();
        let t = clip.frames[0][0];
        assert_eq!(t.translation, [3., 6., 0.]);
        let [x, y, z, w] = t.rotation;
        assert!((Quat { x, y, z, w }.rotate([0., 0., 1.])[0] - 1.).abs() < 1e-5);
        for bad in [
            raw.replace("0.01", "NaN"),
            raw.replace("Xrotation", "Yrotation"),
            raw.replace("Frames: 1", "Frames: 500000"),
            format!("{raw} 1"),
            raw.replace("90 90 0", "90 0"),
        ] {
            assert!(parse(&bad).is_err());
        }
    }
}
