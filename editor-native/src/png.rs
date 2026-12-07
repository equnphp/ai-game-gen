//! 随包插图的 PNG 解码：8 位真彩或带透明通道、非隔行扫描。
//! 只用于编译期嵌入的本地资源，不读取用户文件，因此对不支持的编码直接报错而不猜测。
use eframe::egui;
use flate2::read::ZlibDecoder;
use std::io::Read;

const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

fn u32be(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

pub(crate) fn decode(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    if bytes.len() < 8 || bytes[..8] != SIGNATURE {
        return Err("PNG_SIGNATURE".into());
    }
    let mut header = None;
    let mut packed = Vec::new();
    let mut rest = &bytes[8..];
    while rest.len() >= 12 {
        let length = u32be(rest) as usize;
        let kind = &rest[4..8];
        let Some(data) = rest.get(8..8 + length) else {
            return Err("PNG_CHUNK_TRUNCATED".into());
        };
        match kind {
            b"IHDR" if data.len() == 13 => {
                header = Some((
                    u32be(&data[..4]) as usize,
                    u32be(&data[4..]) as usize,
                    data[8],
                    data[9],
                    data[12],
                ));
            }
            b"IDAT" => packed.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        rest = &rest[12 + length..];
    }
    let (width, height, depth, color, interlace) = header.ok_or("PNG_HEADER_MISSING")?;
    if depth != 8 || interlace != 0 || !matches!(color, 2 | 6) || width == 0 || height == 0 {
        return Err("PNG_ENCODING_UNSUPPORTED".into());
    }
    let channels = if color == 6 { 4 } else { 3 };
    let mut inflated = Vec::new();
    ZlibDecoder::new(packed.as_slice())
        .take((1 + height * (1 + width * channels)) as u64)
        .read_to_end(&mut inflated)
        .map_err(|e| e.to_string())?;
    let stride = width * channels;
    if inflated.len() < height * (stride + 1) {
        return Err("PNG_PIXELS_TRUNCATED".into());
    }
    let mut pixels = vec![0u8; height * stride];
    for row in 0..height {
        let source = &inflated[row * (stride + 1)..][..stride + 1];
        let (filter, line) = source.split_first().ok_or("PNG_ROW_MISSING")?;
        let (before, rest) = pixels.split_at_mut(row * stride);
        let above = row
            .checked_sub(1)
            .map(|_| &before[before.len() - stride..]);
        let target = &mut rest[..stride];
        for index in 0..stride {
            let left = index
                .checked_sub(channels)
                .map(|at| target[at])
                .unwrap_or(0);
            let up = above.map(|line| line[index]).unwrap_or(0);
            let corner = above
                .zip(index.checked_sub(channels))
                .map(|(line, at)| line[at])
                .unwrap_or(0);
            let predicted = match filter {
                0 => 0u8,
                1 => left,
                2 => up,
                3 => ((left as u16 + up as u16) / 2) as u8,
                4 => {
                    let (estimate, a, b, c) = (left as i16 + up as i16 - corner as i16, left, up, corner);
                    let (da, db, dc) = ((estimate - a as i16).abs(), (estimate - b as i16).abs(), (estimate - c as i16).abs());
                    if da <= db && da <= dc { a } else if db <= dc { b } else { c }
                }
                _ => return Err("PNG_FILTER_UNSUPPORTED".into()),
            };
            target[index] = line[index].wrapping_add(predicted);
        }
    }
    Ok(match channels {
        4 => egui::ColorImage::from_rgba_unmultiplied([width, height], &pixels),
        _ => egui::ColorImage::from_rgb([width, height], &pixels),
    })
}

/// 以 cover 方式铺满目标矩形时对应的贴图坐标，保持插图比例并居中裁切。
pub(crate) fn cover_uv(size: [usize; 2], rect: egui::Rect) -> egui::Rect {
    let (width, height) = (size[0] as f32, size[1] as f32);
    let scale = (rect.width() / width).max(rect.height() / height);
    let visible = egui::vec2(rect.width() / (scale * width), rect.height() / (scale * height));
    let offset = egui::vec2((1. - visible.x) / 2., (1. - visible.y) / 2.);
    egui::Rect::from_min_max(offset.to_pos2(), (offset + visible).to_pos2())
}
#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn decodes_rgb_rgba_and_row_filters() {
        let cases = [
            (include_bytes!("png_fixtures/rgb.png").as_slice(), 3, 2),
            (include_bytes!("png_fixtures/rgba.png").as_slice(), 2, 2),
            (include_bytes!("png_fixtures/filter-none.png").as_slice(), 3, 2),
            (include_bytes!("png_fixtures/filter-sub.png").as_slice(), 3, 2),
            (include_bytes!("png_fixtures/filter-up.png").as_slice(), 3, 2),
            (include_bytes!("png_fixtures/filter-average.png").as_slice(), 3, 2),
            (include_bytes!("png_fixtures/filter-paeth.png").as_slice(), 3, 2),
        ];
        for (bytes, width, height) in cases {
            let image = decode(bytes).expect("valid PNG");
            assert_eq!(image.size, [width, height]);
        }

        let rgb = decode(include_bytes!("png_fixtures/rgb.png")).unwrap();
        assert_eq!(rgb.pixels[0].to_array(), [2, 4, 8, 255]);
        // 夹具的源像素是 (13, 14, 15, 16)；egui 按预乘透明度保存颜色。
        let rgba = decode(include_bytes!("png_fixtures/rgba.png")).unwrap();
        assert_eq!(rgba.pixels[3].to_array(), [1, 1, 1, 16]);
    }

    #[test]
    fn rejects_unsupported_png_inputs() {
        // 第 28 字节是这个最小夹具里 IHDR 的最后一个字段（隔行方法）。
        assert_eq!(include_bytes!("png_fixtures/bad-interlace.png")[28], 1);
        assert!(decode(include_bytes!("png_fixtures/bad-signature.png")).is_err());
        assert!(decode(include_bytes!("png_fixtures/bad-palette.png")).is_err());
        assert!(decode(include_bytes!("png_fixtures/bad-interlace.png")).is_err());
    }
}
