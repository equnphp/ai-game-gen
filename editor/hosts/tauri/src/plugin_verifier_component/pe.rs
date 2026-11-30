// 只从已绑定的只读文件解析 PE；核对成功前不映射或执行任何库代码。
use crate::wire::{need, Result};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Seek, SeekFrom},
};

use super::{io_result, unavailable, UNAVAILABLE};

struct Section {
    rva: u32,
    offset: u32,
    size: u32,
    mapped_end: u32,
    executable: bool,
}

struct Image<'a> {
    file: &'a mut File,
    directories: Vec<(u32, u32)>,
    sections: Vec<Section>,
}

pub(super) struct Imports {
    pub direct: BTreeSet<String>,
    pub delay: BTreeSet<String>,
}

pub(super) fn verify(file: &mut File, file_size: u64, exports: &[&str]) -> Result<Imports> {
    let mut image = Image::read(file, file_size)?;
    image.check_exports(exports)?;
    Ok(Imports {
        direct: image.read_imports(1, 20, 12)?,
        delay: image.read_imports(13, 32, 4)?,
    })
}

impl<'a> Image<'a> {
    fn read(file: &'a mut File, size: u64) -> Result<Self> {
        let dos = read_at::<64>(file, 0)?;
        let offset = u64::from(le32(&dos[60..64]));
        need(&dos[..2] == b"MZ" && offset >= 64 && offset + 24 <= size, UNAVAILABLE)?;
        let header = read_at::<24>(file, offset)?;
        let section_count = u64::from(le16(&header[6..8]));
        let optional_size = u64::from(le16(&header[20..22]));
        let section_table = offset + 24 + optional_size;
        need(
            &header[..4] == b"PE\0\0"
                && le16(&header[4..6]) == 0x8664
                && le16(&header[22..24]) & 0x2000 != 0
                && (1..=96).contains(&section_count)
                && optional_size >= 112
                && section_table + section_count * 40 <= size,
            UNAVAILABLE,
        )?;
        let optional = read_at::<112>(file, offset + 24)?;
        let count = u64::from(le32(&optional[108..112]));
        need(
            le16(&optional[..2]) == 0x20b && count <= 16 && 112 + count * 8 <= optional_size,
            UNAVAILABLE,
        )?;
        let mut directories = Vec::new();
        for index in 0..count {
            let row = read_at::<8>(file, offset + 24 + 112 + index * 8)?;
            directories.push((le32(&row[..4]), le32(&row[4..])));
        }
        let mut sections = Vec::<Section>::new();
        for index in 0..section_count {
            let row = read_at::<40>(file, section_table + index * 40)?;
            let rva = le32(&row[12..16]);
            let size_raw = le32(&row[16..20]);
            let offset_raw = le32(&row[20..24]);
            let mapped = le32(&row[8..12]).max(size_raw);
            need(u64::from(offset_raw) + u64::from(size_raw) <= size, UNAVAILABLE)?;
            let end = rva.checked_add(mapped).ok_or_else(unavailable)?;
            // 只读取确实存在于文件中的段字节，虚拟零填充不能当作目录或名字。
            if mapped != 0 {
                need(sections.iter().all(|s| end <= s.rva || rva >= s.mapped_end), UNAVAILABLE)?;
                sections.push(Section {
                    rva,
                    offset: offset_raw,
                    size: size_raw,
                    mapped_end: end,
                    executable: le32(&row[36..40]) & 0x2000_0000 != 0,
                });
            }
        }
        Ok(Self { file, directories, sections })
    }

    fn section(&self, rva: u32, bytes: u32) -> Result<(u64, u32)> {
        let last = rva.checked_add(bytes).ok_or_else(unavailable)?;
        let section = self.sections.iter().find(|s| rva >= s.rva && last <= s.rva + s.size)
            .ok_or_else(unavailable)?;
        Ok((u64::from(section.offset) + u64::from(rva - section.rva), section.rva + section.size - rva))
    }

    fn read_rva<const N: usize>(&mut self, rva: u32) -> Result<[u8; N]> {
        let (offset, _) = self.section(rva, N as u32)?;
        read_at(self.file, offset)
    }

    fn name(&mut self, rva: u32) -> Result<String> {
        let (offset, remaining) = self.section(rva, 1)?;
        let mut bytes = [0u8; 129];
        let length = bytes.len().min(remaining as usize);
        io_result(self.file.seek(SeekFrom::Start(offset)))?;
        io_result(self.file.read_exact(&mut bytes[..length]))?;
        let end = bytes[..length].iter().position(|&b| b == 0).ok_or_else(unavailable)?;
        let name = &bytes[..end];
        need(!name.is_empty() && name.iter().all(|&b| b.is_ascii_alphanumeric() || b"._-".contains(&b)), UNAVAILABLE)?;
        String::from_utf8(name.to_vec()).map_err(|_| unavailable())
    }

    fn read_imports(&mut self, index: usize, stride: usize, name_offset: usize) -> Result<BTreeSet<String>> {
        let mut imports = BTreeSet::new();
        let (start, bytes) = self.directories.get(index).copied().unwrap_or_default();
        if start == 0 && bytes == 0 {
            return Ok(imports);
        }
        need(start != 0 && bytes as usize >= stride, UNAVAILABLE)?;
        let (offset, _) = self.section(start, bytes)?;
        for position in 0..(bytes as usize / stride).min(129) {
            let mut entry = [0u8; 32];
            io_result(self.file.seek(SeekFrom::Start(offset + (position * stride) as u64)))?;
            io_result(self.file.read_exact(&mut entry[..stride]))?;
            if entry[..stride].iter().all(|&byte| byte == 0) {
                return Ok(imports);
            }
            if index == 13 {
                // 延迟导入只接受当前工具链生成的 RVA 表。
                need(le32(&entry[..4]) == 1, UNAVAILABLE)?;
            }
            let name = self.name(le32(&entry[name_offset..name_offset + 4]))?.to_ascii_lowercase();
            need(name.ends_with(".dll"), UNAVAILABLE)?;
            imports.insert(name);
            need(imports.len() <= 128, UNAVAILABLE)?;
        }
        Err(unavailable())
    }

    fn check_exports(&mut self, expected: &[&str]) -> Result<()> {
        let (start, size) = self.directories.first().copied().ok_or_else(unavailable)?;
        let end = start.checked_add(size).ok_or_else(unavailable)?;
        need(start != 0 && size >= 40, UNAVAILABLE)?;
        self.section(start, size)?;
        let header = self.read_rva::<40>(start)?;
        let function_count = le32(&header[20..24]);
        let name_count = le32(&header[24..28]);
        let functions = le32(&header[28..32]);
        let names = le32(&header[32..36]);
        let ordinals = le32(&header[36..40]);
        need(name_count <= 4096 && name_count <= function_count, UNAVAILABLE)?;
        self.section(names, name_count * 4)?;
        self.section(ordinals, name_count * 2)?;
        self.section(functions, function_count.checked_mul(4).ok_or_else(unavailable)?)?;
        let mut seen = BTreeSet::new();
        for index in 0..name_count {
            let name_rva = le32(&self.read_rva::<4>(names + index * 4)?);
            let name = self.name(name_rva)?;
            if expected.contains(&name.as_str()) {
                need(seen.insert(name), UNAVAILABLE)?;
                let ordinal = u32::from(le16(&self.read_rva::<2>(ordinals + index * 2)?));
                need(ordinal < function_count, UNAVAILABLE)?;
                let address = le32(&self.read_rva::<4>(functions + ordinal * 4)?);
                // 落在导出目录范围内的地址是转发字符串，不能用于 verifier ABI。
                need(address != 0 && !(start..end).contains(&address), UNAVAILABLE)?;
                self.section(address, 1)?;
                need(self.sections.iter().any(|s| s.executable && (s.rva..s.mapped_end).contains(&address)), UNAVAILABLE)?;
            }
        }
        need(seen.len() == expected.len(), UNAVAILABLE)
    }
}

fn read_at<const N: usize>(file: &mut File, offset: u64) -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    io_result(file.seek(SeekFrom::Start(offset)))?;
    io_result(file.read_exact(&mut bytes))?;
    Ok(bytes)
}

fn le16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}
