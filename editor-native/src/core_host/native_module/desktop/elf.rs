use super::SQLITE;
use crate::core_host::wire::{Fault, Result, need};
use std::{collections::HashSet, ops::Range};

// 保留 PT_LOAD 的文件区间，动态字符串表必须完整落在其中一个实际文件区间内。
struct LoadSegment {
    address: u64,
    data: Range<usize>,
}
fn fail() -> Fault {
    Fault::new("LIBRARY_INVALID")
}
fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}
fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}
fn file_range(offset: u64, length: u64, maximum: usize) -> Result<Range<usize>> {
    let end = offset
        .checked_add(length)
        .filter(|&n| n <= maximum as u64)
        .ok_or_else(fail)?;
    Ok(offset as usize..end as usize)
}

pub(super) fn check_dynamic(bytes: &[u8], name: &str) -> Result<()> {
    // Android 另接受同代私有组装器：它只依赖 NDK 系统库，不链接 SQLite，导出表只有合同锚点。
    let known = [super::CORE, "libggartifact.so", SQLITE].contains(&name)
        || (cfg!(target_os = "android") && name == "libc++_shared.so");
    #[cfg(target_os = "android")]
    let known = known || name == crate::core_host::native_module::android::ASSEMBLER;
    need(known, "LIBRARY_INVALID")?;
    // 上层已校验 ELF64 小端头、共享对象类型与宿主机器号。
    let count = u16_at(bytes, 56) as u64;
    need(
        u16_at(bytes, 54) == 56 && (1..=512).contains(&count),
        "LIBRARY_INVALID",
    )?;
    let headers = file_range(u64_at(bytes, 32), count * 56, bytes.len())?;
    let mut loads = Vec::new();
    let mut dynamic = None;
    for ph in bytes[headers].chunks_exact(56) {
        let kind = u32_at(ph, 0);
        let data = file_range(u64_at(ph, 8), u64_at(ph, 32), bytes.len())?;
        if kind == 1 {
            loads.push(LoadSegment {
                address: u64_at(ph, 16),
                data,
            });
        } else if kind == 2 {
            need(dynamic.replace(data).is_none(), "LIBRARY_INVALID")?;
        } else {
            // 业务共享库不可带独立的程序解释器。
            need(kind != 3, "LIBRARY_INVALID")?;
        }
    }
    let dynamic = &bytes[dynamic.ok_or_else(fail)?];
    need(
        !dynamic.is_empty() && dynamic.len() % 16 == 0,
        "LIBRARY_INVALID",
    )?;
    let (mut address, mut size, mut soname) = (None, None, None);
    let mut dependencies = Vec::new();
    let mut terminated = false;
    for entry in dynamic.chunks_exact(16) {
        let value = u64_at(entry, 8);
        match u64_at(entry, 0) {
            0 => {
                terminated = true;
                break;
            }
            1 => {
                need(dependencies.len() < 32, "LIBRARY_INVALID")?;
                dependencies.push(value);
            }
            5 => need(address.replace(value).is_none(), "LIBRARY_INVALID")?,
            10 => need(size.replace(value).is_none(), "LIBRARY_INVALID")?,
            14 => need(soname.replace(value).is_none(), "LIBRARY_INVALID")?,
            // 禁止组件追加搜索路径、auditor 或库转发。
            15 | 29 | 0x6ffffefb | 0x6ffffefc | 0x7ffffffd | 0x7fffffff => return Err(fail()),
            _ => {}
        }
    }
    need(terminated, "LIBRARY_INVALID")?;
    let address = address.ok_or_else(fail)?;
    let size = size.ok_or_else(fail)?;
    let mut tables = loads.iter().filter_map(|load| {
        let local = address.checked_sub(load.address)?;
        let matched = file_range(local, size, load.data.len()).ok()?;
        Some(&bytes[load.data.start + matched.start..load.data.start + matched.end])
    });
    let strings = tables.next().ok_or_else(fail)?;
    need(
        tables.next().is_none() && !strings.is_empty(),
        "LIBRARY_INVALID",
    )?;
    let read = |at: u64| -> Result<&str> {
        let value = strings.get(at as usize..).ok_or_else(fail)?;
        let end = value
            .iter()
            .take(256)
            .position(|&b| b == 0)
            .ok_or_else(fail)?;
        std::str::from_utf8(&value[..end]).map_err(|_| fail())
    };
    need(read(soname.ok_or_else(fail)?)? == name, "LIBRARY_INVALID")?;
    #[cfg(target_os = "linux")]
    let loader = if cfg!(target_arch = "aarch64") {
        "ld-linux-aarch64.so.1"
    } else {
        "ld-linux-x86-64.so.2"
    };
    #[cfg(target_os = "linux")]
    let system = [
        loader,
        "libc.so.6",
        "libm.so.6",
        "libstdc++.so.6",
        "libgcc_s.so.1",
        "libdl.so.2",
        "libpthread.so.0",
        "librt.so.1",
    ];
    // Android 发行按 r27d 实物接受 NDK 系统库及同代私有 SQLite。
    #[cfg(target_os = "android")]
    let system = ["libc.so", "libm.so", "libdl.so", "liblog.so"];
    let mut seen = HashSet::new();
    for at in dependencies {
        let dependency = read(at)?;
        need(
            (system.contains(&dependency)
                || dependency == SQLITE
                || (cfg!(target_os = "android")
                    && dependency == "libc++_shared.so"
                    && dependency != name))
                && seen.insert(dependency),
            "LIBRARY_INVALID",
        )?;
    }
    need(
        seen.contains(SQLITE) == (name == super::CORE || name == "libggartifact.so"),
        "SQLITE_RUNTIME_INVALID",
    )
}
