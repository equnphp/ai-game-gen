//! 固定上游 Windows x64 ZIP 的单入口读取。先校验原始归档身份，再交给 deflate 解码。

use crate::core_host::open_selected_file;
use crate::opencode_archive::ArchiveReceipt;
use flate2::bufread::DeflateDecoder;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

pub(super) const ENTRY_BYTES: u64 = 179_754_048;
pub(super) const ENTRY_SHA256: &str =
    "sha256:19b184cea2ee6fd93aba1d88af5d6ec1d1ff66bc39d92f24c89ff0d1f281eb50";
const MEMBER: &[u8] = b"opencode.exe";

pub(super) fn extract(
    archive: &Path,
    receipt: &ArchiveReceipt,
    output: &Path,
) -> Result<(), String> {
    let mut source = open_selected_file(archive)?;
    if source
        .metadata()
        .map_err(|_| "OPENCODE_ARCHIVE_OPEN_FAILED")?
        .len()
        != receipt.bytes
    {
        return Err("OPENCODE_ARCHIVE_CHANGED".into());
    }
    // 原始归档来源可能变化。复核并解码同次读取的字节，避免按旧预检打开另一份文件。
    let mut raw = Vec::with_capacity(receipt.bytes as usize);
    (&mut source)
        .take(receipt.bytes + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "OPENCODE_ARCHIVE_READ_FAILED")?;
    if raw.len() as u64 != receipt.bytes
        || format!("sha256:{:x}", Sha256::digest(&raw)) != receipt.sha256
    {
        return Err("OPENCODE_ARCHIVE_CHANGED".into());
    }
    let body = member_bytes(&raw)?;
    let mut decoder = DeflateDecoder::new(body);
    let mut target = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(output)
        .map_err(|_| "OPENCODE_ENTRY_CREATE_FAILED")?;
    let mut digest = Sha256::new();
    let mut total = 0_u64;
    let mut chunk = [0_u8; 64 * 1024];
    loop {
        let count = decoder
            .read(&mut chunk)
            .map_err(|_| "OPENCODE_DEFLATE_FAILED")?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > ENTRY_BYTES {
            return Err("OPENCODE_DEFLATE_LIMIT".into());
        }
        digest.update(&chunk[..count]);
        target
            .write_all(&chunk[..count])
            .map_err(|_| "OPENCODE_ENTRY_WRITE_FAILED")?;
    }
    if decoder.total_in() != body.len() as u64
        || total != ENTRY_BYTES
        || format!("sha256:{:x}", digest.finalize()) != ENTRY_SHA256
    {
        return Err("OPENCODE_ENTRY_IDENTITY_MISMATCH".into());
    }
    target
        .sync_all()
        .map_err(|_| "OPENCODE_ENTRY_WRITE_FAILED")?;
    verify_entry(&mut target)
}

// 该产品路由只接收实际锁定的普通单卷 ZIP。两个头必须描述同一个普通根级文件。
fn member_bytes(raw: &[u8]) -> Result<&[u8], String> {
    fn u16_at(data: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(data[at..at + 2].try_into().expect("已核头长度"))
    }
    fn u32_at(data: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(data[at..at + 4].try_into().expect("已核头长度"))
    }
    let invalid = || "OPENCODE_ZIP_LAYOUT_UNSUPPORTED".to_owned();
    let end_offset = raw.len().checked_sub(22).ok_or_else(invalid)?;
    let end = &raw[end_offset..];
    if u32_at(end, 0) != 0x06054b50
        || end[4..12] != [0, 0, 0, 0, 1, 0, 1, 0]
        || u16_at(end, 20) != 0
    {
        return Err(invalid());
    }
    let central_offset = u32_at(end, 16) as usize;
    if central_offset < 42
        || central_offset.checked_add(u32_at(end, 12) as usize) != Some(end_offset)
    {
        return Err(invalid());
    }
    let central = &raw[central_offset..end_offset];
    let local = &raw[..42];
    if central.len() != 46 + MEMBER.len()
        || u32_at(central, 0) != 0x02014b50
        || u16_at(central, 8) != 0
        || u16_at(central, 10) != 8
        || u16_at(central, 28) as usize != MEMBER.len()
        || central[30..36] != [0; 6]
        || u32_at(central, 38) != 0
        || u32_at(central, 42) != 0
        || &central[46..] != MEMBER
        || u32_at(local, 0) != 0x04034b50
        || u16_at(local, 6) != 0
        || u16_at(local, 8) != 8
        || u16_at(local, 26) as usize != MEMBER.len()
        || u16_at(local, 28) != 0
        || &local[30..] != MEMBER
        || u32_at(local, 14) != u32_at(central, 16)
        || u32_at(local, 18) != u32_at(central, 20)
        || u32_at(local, 22) != u32_at(central, 24)
        || u32_at(local, 22) as u64 != ENTRY_BYTES
        || u32_at(local, 18) as usize != central_offset - local.len()
    {
        return Err(invalid());
    }
    Ok(&raw[local.len()..central_offset])
}

pub(super) fn verify_entry(file: &mut File) -> Result<(), String> {
    if file
        .metadata()
        .map_err(|_| "OPENCODE_ENTRY_OPEN_FAILED")?
        .len()
        != ENTRY_BYTES
    {
        return Err("OPENCODE_ENTRY_IDENTITY_MISMATCH".into());
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "OPENCODE_ENTRY_READ_FAILED")?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos)
        .map_err(|_| "OPENCODE_ENTRY_READ_FAILED")?;
    let pe_at = u32::from_le_bytes(dos[60..64].try_into().expect("固定 DOS 头长度")) as u64;
    if &dos[..2] != b"MZ" || !(64..=1024 * 1024).contains(&pe_at) {
        return Err("OPENCODE_PE_INVALID".into());
    }
    file.seek(SeekFrom::Start(pe_at))
        .map_err(|_| "OPENCODE_ENTRY_READ_FAILED")?;
    let mut pe = [0; 26];
    file.read_exact(&mut pe)
        .map_err(|_| "OPENCODE_ENTRY_READ_FAILED")?;
    let characteristics = u16::from_le_bytes([pe[22], pe[23]]);
    if &pe[..6] != b"PE\0\0\x64\x86" || &pe[24..26] != b"\x0b\x02" || characteristics & 0x2002 != 2
    {
        return Err("OPENCODE_PE_WRONG_MACHINE".into());
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "OPENCODE_ENTRY_READ_FAILED")?;
    let mut digest = Sha256::new();
    let mut reader = file.take(ENTRY_BYTES + 1);
    let total =
        std::io::copy(&mut reader, &mut digest).map_err(|_| "OPENCODE_ENTRY_READ_FAILED")?;
    if total != ENTRY_BYTES || format!("sha256:{:x}", digest.finalize()) != ENTRY_SHA256 {
        return Err("OPENCODE_ENTRY_IDENTITY_MISMATCH".into());
    }
    Ok(())
}
