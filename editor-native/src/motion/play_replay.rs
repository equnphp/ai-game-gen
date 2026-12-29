//! 只压缩长多关时的磁盘表示。内层仍是 Session 输出的完整原件，不能借此增加步数或换存档身份。
use super::super::slot_store::LIMIT;
use super::{INVALID, Progress, Slot, json};
use crate::gameplay::SAVE_BYTES;
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::{borrow::Cow, io::Write};
type Result<T> = std::result::Result<T, &'static str>;
const TAG: &str = "zlib1:";
const THRESHOLD: usize = 1024 * 1024;
const BAD: &str = "PLAY_REPLAY_ENCODING";
const FULL: &str = "PLAY_CHECKPOINT_SIZE";

pub(super) fn decode(value: &str, multi: bool) -> Result<Cow<'_, [u8]>> {
    if value.starts_with('{') && value.len() <= SAVE_BYTES {
        return Ok(Cow::Borrowed(value.as_bytes()));
    }
    if !multi || value.len() > LIMIT {
        return Err(BAD);
    }
    let (n, hex) = value
        .strip_prefix(TAG)
        .and_then(|v| v.split_once(':'))
        .ok_or(BAD)?;
    if n.starts_with('0')
        || n.len() > 8
        || !n.bytes().all(|v| v.is_ascii_digit())
        || hex.is_empty()
        || hex.len() % 2 != 0
    {
        return Err(BAD);
    }
    let n = n.parse::<usize>().map_err(|_| BAD)?;
    if !(THRESHOLD + 1..=SAVE_BYTES).contains(&n) {
        return Err(BAD);
    }
    fn digit(c: u8) -> Result<u8> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            _ => Err(BAD),
        }
    }
    let input = hex
        .as_bytes()
        .chunks_exact(2)
        .map(|p| Ok(digit(p[0])? << 4 | digit(p[1])?))
        .collect::<Result<Vec<u8>>>()?;
    let mut stream = Decompress::new(true);
    let mut out = Vec::new();
    // 从计数器取得真正被解码器消耗的字节数；即使恰好填满 N，仍需观察流尾和校验。
    let mut block = [0u8; 16384];
    loop {
        let start = stream.total_in() as usize;
        let used = stream.total_out();
        let cap = block.len().min(n - out.len() + 1);
        let status = stream
            .decompress(&input[start..], &mut block[..cap], FlushDecompress::None)
            .map_err(|_| BAD)?;
        let count = (stream.total_out() - used) as usize;
        if count > n - out.len() {
            return Err(BAD);
        }
        out.extend_from_slice(&block[..count]);
        if status == Status::StreamEnd {
            if stream.total_in() != input.len() as u64 || out.len() != n || !out.starts_with(b"{") {
                return Err(BAD);
            }
            return Ok(Cow::Owned(out));
        }
        if count == 0 && stream.total_in() == start as u64 {
            return Err(BAD);
        }
    }
}
fn size(key: &str, generation: u64, value: &Progress) -> Result<usize> {
    let checksum = Slot::digest(key, generation, value)?;
    let stored = Slot {
        key: key.to_owned(),
        generation,
        checksum,
        value,
    };
    Ok(json(&stored)?.len())
}

pub(super) fn prepare(
    key: &str,
    generation: u64,
    value: Progress,
    multi: bool,
) -> Result<Progress> {
    let n = value.replay.len();
    if n > SAVE_BYTES {
        return Err(FULL);
    }
    if n <= THRESHOLD {
        return Ok(value);
    }
    let plain_size = if n > LIMIT {
        usize::MAX
    } else {
        size(key, generation, &value)?
    };
    if multi {
        let compressed = (|| {
            let mut stream = ZlibEncoder::new(Vec::new(), Compression::fast());
            stream.write_all(value.replay.as_bytes())?;
            stream.finish()
        })();
        if let Ok(blob) = compressed
            && !blob.is_empty()
            && blob.len() <= LIMIT / 2
        {
            let mut text = format!("{TAG}{n}:");
            const HEX: &[u8; 16] = b"0123456789abcdef";
            text.reserve(blob.len() * 2);
            for b in blob {
                text.push(HEX[(b >> 4) as usize] as char);
                text.push(HEX[(b & 15) as usize] as char);
            }
            let packed = Progress {
                cursor: value.cursor,
                replay: text,
            };
            let len = size(key, generation, &packed)?;
            if len < plain_size && len <= LIMIT {
                if decode(&packed.replay, true)?.as_ref() != value.replay.as_bytes() {
                    return Err(INVALID);
                }
                return Ok(packed);
            }
        }
    }
    if plain_size > LIMIT {
        return Err(FULL);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn progress(size: usize) -> Progress {
        Progress {
            cursor: crate::gameplay::Cursor {
                run: uuid::Uuid::from_u128(2),
                sequence: 1,
            },
            replay: format!("{{\"data\":\"{}\"}}", "a".repeat(size - 11)),
        }
    }
    #[test]
    fn threshold_legacy_and_oversize() {
        for n in [THRESHOLD - 1, THRESHOLD, THRESHOLD + 1] {
            for multi in [false, true] {
                let p = prepare("k", 1, progress(n), multi).unwrap();
                assert_eq!(p.replay.starts_with(TAG), multi && n > THRESHOLD);
                assert_eq!(
                    decode(&p.replay, multi).unwrap().as_ref(),
                    progress(n).replay.as_bytes()
                );
            }
        }
        assert!(matches!(
            prepare("key", 1, progress(LIMIT), false),
            Err(FULL)
        ));
        assert!(
            prepare("key", 1, progress(LIMIT), true)
                .unwrap()
                .replay
                .starts_with(TAG)
        );
    }
    #[test]
    fn stream_must_end_once_at_the_declared_size() {
        let n = THRESHOLD + 100;
        let p = prepare("key", 1, progress(n), true).unwrap().replay;
        assert!(decode(&p, false).is_err());
        let (_, blob) = p.rsplit_once(':').unwrap();
        for bad in [
            format!("{p}00"),
            format!("{p}{blob}"),
            p[..p.len() - 2].into(),
            p.replace("zlib1:", "zlib2:"),
            format!("{TAG}0{n}:{blob}"),
            format!("{TAG}{}:{blob}", n + 1),
            format!("{TAG}{}:{blob}", n - 1),
            format!("{TAG}{n}:{}", blob.to_ascii_uppercase()),
            format!("{TAG}{n}:{}ff00", &blob[..blob.len() - 4]),
        ] {
            assert!(decode(&bad, true).is_err())
        }
    }
}
