//! 素材私有槽按项目分支与内容寻址。预览、撤销和历史版本共享同一原件，不把图片塞进对话。
use super::{Book, SlotStore, key};
use crate::gameplay::hud::{UiProgram, pages::Artwork};
use sha2::{Digest, Sha256};
use std::{
    io::{Cursor, Read},
    path::Path,
};
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "PLAY_UI_IMAGE_INVALID";
const MAX: usize = 2 * 1024 * 1024;

fn decode(bytes: &[u8]) -> Result<egui::ColorImage> {
    if bytes.is_empty() || bytes.len() > MAX {
        return Err(BAD);
    }
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: 12 * 1024 * 1024,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_ignore_text_chunk(true);
    let info = decoder.read_header_info().map_err(|_| BAD)?;
    if !(1..=1024).contains(&info.width) || !(1..=1024).contains(&info.height) {
        return Err(BAD);
    }
    let mut reader = decoder.read_info().map_err(|_| BAD)?;
    if reader.info().animation_control.is_some() {
        return Err(BAD);
    }
    let mut out = vec![
        0;
        reader
            .output_buffer_size()
            .filter(|n| *n <= 4 * 1024 * 1024)
            .ok_or(BAD)?
    ];
    let frame = reader.next_frame(&mut out).map_err(|_| BAD)?;
    reader.finish().map_err(|_| BAD)?;
    let pixels = &out[..frame.buffer_size()];
    let size = [frame.width as usize, frame.height as usize];
    use png::ColorType::*;
    Ok(match frame.color_type {
        Rgba => egui::ColorImage::from_rgba_unmultiplied(size, pixels),
        Rgb => egui::ColorImage::from_rgb(size, pixels),
        Grayscale => egui::ColorImage::from_gray(size, pixels),
        GrayscaleAlpha => egui::ColorImage::new(
            size,
            pixels
                .chunks_exact(2)
                .map(|p| egui::Color32::from_rgba_unmultiplied(p[0], p[0], p[0], p[1]))
                .collect(),
        ),
        Indexed => return Err(BAD),
    })
}
impl Book {
    fn art_key(&self, hash: &str) -> Result<String> {
        key(&("gg-play-image/1", &self.key, hash))
    }
    pub(crate) fn import_ui_png(&self, path: &Path) -> Result<Artwork> {
        if !path.is_absolute()
            || !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= MAX as u64)
        {
            return Err(BAD);
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|_| BAD)?
            .take(MAX as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| BAD)?;
        let image = decode(&bytes)?;
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let id = self.art_key(&hash)?;
        let store = SlotStore::open(&self.root, &id)?;
        // 不覆盖任何异名或未验证的对象。相同图片重复导入只读回一次。
        if store.read(0)?.as_deref() != Some(&bytes[..]) {
            store.replace(0, &bytes)?;
            if store.read(0)?.as_deref() != Some(&bytes[..]) {
                return Err(BAD);
            }
        }
        Ok(Artwork::Png {
            hash,
            pixels: image.size.map(|v| v as u32),
        })
    }
    pub(crate) fn ui_png(&self, hash: &str, pixels: [u32; 2]) -> Result<egui::ColorImage> {
        let id = self.art_key(hash)?;
        let bytes = super::ui::existing(self, &id)?
            .ok_or(BAD)?
            .read(0)?
            .ok_or(BAD)?;
        if format!("{:x}", Sha256::digest(&bytes)) != hash {
            return Err(BAD);
        }
        let image = decode(&bytes)?;
        if image.size.map(|v| v as u32) != pixels {
            return Err(BAD);
        }
        Ok(image)
    }
    pub(crate) fn verify_art(&self, p: &UiProgram) -> Result<()> {
        for (hash, pixels) in p.pngs()? {
            self.ui_png(hash, pixels)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn png_is_bounded_integrity_checked_and_branch_local() {
        let id = uuid::Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("game-ui-{id}"));
        std::fs::create_dir(&dir).unwrap();
        let mut bytes = vec![];
        {
            let mut enc = png::Encoder::new(&mut bytes, 2, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.write_header()
                .unwrap()
                .write_image_data(&[255, 0, 0, 255, 0, 80, 30, 0])
                .unwrap();
        }
        let file = dir.join("图片.png");
        std::fs::write(&file, &bytes).unwrap();
        let mut b = Book::open(&dir, id, "main").unwrap();
        let art = b.import_ui_png(&file).unwrap();
        assert_eq!(art, b.import_ui_png(&file).unwrap());
        let Artwork::Png { hash, pixels } = art else {
            panic!()
        };
        assert_eq!(pixels, [2, 1]);
        assert_eq!(
            b.ui_png(&hash, pixels).unwrap().pixels[0],
            egui::Color32::RED
        );
        assert!(b.ui_png(&hash, [1, 1]).is_err());
        assert!(
            Book::open(&dir, id, "other")
                .unwrap()
                .ui_png(&hash, pixels)
                .is_err()
        );
        assert!(decode(&bytes[..bytes.len() / 2]).is_err());
        assert!(decode(&vec![0; MAX + 1]).is_err());
        let spec = crate::gameplay::blueprint::parse(
            r#"{"title":"试炼","genre":5,"view":"Side","seed":7,"length":2,"difficulty":1}"#,
        )
        .unwrap();
        b.adopt(0, "scene", uuid::Uuid::new_v4(), spec).unwrap();
        let mut program = UiProgram::default();
        program.pages=serde_json::from_str(&r#"[{"id":"display","title":"欢迎","widgets":[{"id":"logo","kind":"image","rect":[100,100,800,300],"image":{"art":{"png":{"hash":"HASH","pixels":[2,1]}}}}]}]"#.replace("HASH",&hash)).unwrap();
        let mut invalid = program.clone();
        invalid.pages[0].widgets[0].image.as_mut().unwrap().art = Artwork::Png {
            hash: "f".repeat(64),
            pixels,
        };
        assert!(
            b.adopt_ui(1, 0, uuid::Uuid::new_v4(), Some(invalid))
                .is_err()
        );
        assert_eq!(b.read_ui().unwrap(), (0, None));
        assert_eq!(
            b.adopt_ui(1, 0, uuid::Uuid::new_v4(), Some(program.clone()))
                .unwrap(),
            1
        );
        std::fs::remove_file(&file).unwrap();
        let book = Book::open(&dir, id, "main").unwrap();
        assert_eq!(book.read_ui().unwrap(), (1, Some(program.clone())));
        book.verify_art(&program).unwrap();
        let id = b.art_key(&hash).unwrap();
        SlotStore::open(&dir, &id)
            .unwrap()
            .replace(0, b"tampered")
            .unwrap();
        assert!(b.ui_png(&hash, pixels).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
