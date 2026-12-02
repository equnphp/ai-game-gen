use std::ffi::{OsStr, OsString, c_void};
use std::fs::File;
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, Prefix};
use std::ptr::{null, null_mut};

use super::{DirectoryId, OutputError};

type Raw = *mut c_void;
type Status = i32;

const LIST: u32 = 0x0001;
const ADD_FILE: u32 = 0x0002;
const ADD_DIRECTORY: u32 = 0x0004;
const TRAVERSE: u32 = 0x0020;
const READ_ATTRIBUTES: u32 = 0x0080;
const DELETE: u32 = 0x0001_0000;
const SYNCHRONIZE: u32 = 0x0010_0000;
const READ_FILE: u32 = LIST | READ_ATTRIBUTES;
const READ_DIR: u32 = LIST | TRAVERSE | READ_ATTRIBUTES;
const WRITE_DIR: u32 = READ_DIR | ADD_FILE | ADD_DIRECTORY;
const SHARE_READ: u32 = 1;
const SHARE_RW: u32 = 3;
const DIRECTORY: u32 = 0x10;
const REPARSE: u32 = 0x400;
const OPEN_EXISTING: u32 = 1;
const CREATE_NEW: u32 = 2;
const FILE_NAME_COLLISION: i32 = 0xc000_0035u32 as i32;

#[repr(C)]
struct UnicodeString {
    len: u16,
    capacity: u16,
    data: *const u16,
}

#[repr(C)]
struct ObjectAttributes {
    len: u32,
    root: Raw,
    name: *const UnicodeString,
    flags: u32,
    security: Raw,
    qos: Raw,
}

#[repr(C)]
#[derive(Default)]
struct IoStatus {
    status: usize,
    information: usize,
}

#[repr(C)]
#[derive(Default)]
struct FileId {
    volume_serial: u64,
    id: [u8; 16],
}

#[repr(C)]
#[derive(Default)]
struct FileStandard {
    allocation: i64,
    end: i64,
    links: u32,
    deleting: u8,
    directory: u8,
}

#[repr(C)]
struct RenameInfo {
    replace: u32,
    root: Raw,
    len: u32,
    name: [u16; 1],
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        handle: *mut Raw,
        access: u32,
        attrs: *const ObjectAttributes,
        ios: *mut IoStatus,
        allocation: *const i64,
        file_attrs: u32,
        share: u32,
        disposition: u32,
        options: u32,
        ea: Raw,
        ea_length: u32,
    ) -> Status;
    fn NtSetInformationFile(
        file: Raw,
        ios: *mut IoStatus,
        info: Raw,
        length: u32,
        class: u32,
    ) -> Status;
    fn RtlNtStatusToDosError(status: Status) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: Raw,
        disposition: u32,
        flags: u32,
        template: Raw,
    ) -> Raw;
    fn GetFileInformationByHandleEx(file: Raw, class: u32, output: Raw, length: u32) -> i32;
    fn GetFinalPathNameByHandleW(file: Raw, name: *mut u16, length: u32, flags: u32) -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetVolumeInformationByHandleW(
        file: Raw,
        volume: *mut u16,
        volume_len: u32,
        serial: *mut u32,
        component_len: *mut u32,
        flags: *mut u32,
        filesystem: *mut u16,
        filesystem_len: u32,
    ) -> i32;
    fn CompareStringOrdinal(
        a: *const u16,
        alen: i32,
        b: *const u16,
        blen: i32,
        ignore_case: i32,
    ) -> i32;
    fn FlushFileBuffers(file: Raw) -> i32;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    fn GetAncestor(window: isize, flags: u32) -> isize;
}

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(algorithm: Raw, buffer: *mut u8, length: u32, flags: u32) -> Status;
}

#[link(name = "normaliz")]
unsafe extern "system" {
    fn IsNormalizedString(form: i32, source: *const u16, length: i32) -> i32;
}

pub(super) fn window_owner(hwnd: isize, on_thread: bool) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut process = 0;
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, &mut process);
        thread != 0
            && process == GetCurrentProcessId()
            && GetAncestor(hwnd, 2) == hwnd
            && (!on_thread || thread == GetCurrentThreadId())
    }
}

pub(super) fn random<const N: usize>() -> Result<[u8; N], OutputError> {
    let mut bytes = [0; N];
    // 使用系统首选 CSPRNG，返回错误时不降级为可预测值。
    let status = unsafe { BCryptGenRandom(null_mut(), bytes.as_mut_ptr(), N as u32, 2) };
    if status < 0 {
        Err(status_error(status))
    } else {
        Ok(bytes)
    }
}

pub(super) fn is_nfc(name: &str) -> bool {
    let wide: Vec<_> = name.encode_utf16().collect();
    unsafe { IsNormalizedString(1, wide.as_ptr(), wide.len() as i32) != 0 }
}

pub(super) fn raw(file: &File) -> Raw {
    file.as_raw_handle()
}

fn wide_nul(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn status_error(status: Status) -> OutputError {
    OutputError::Io(io::Error::from_raw_os_error(
        unsafe { RtlNtStatusToDosError(status) } as i32,
    ))
}

fn query<T>(file: &File, class: u32, data: &mut T) -> Result<(), OutputError> {
    let ok = unsafe {
        GetFileInformationByHandleEx(
            raw(file),
            class,
            (data as *mut T).cast(),
            size_of::<T>() as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}

pub(super) fn identity(file: &File, directory: bool) -> Result<DirectoryId, OutputError> {
    let mut tag = [0u32; 2];
    query(file, 9, &mut tag)?;
    let mut standard = FileStandard::default();
    query(file, 1, &mut standard)?;
    if tag[0] & REPARSE != 0
        || (tag[0] & DIRECTORY != 0) != directory
        || standard.deleting != 0
        || (!directory && standard.links != 1)
    {
        return Err(OutputError::UnsafePath);
    }
    let mut id = FileId::default();
    query(file, 18, &mut id)?;
    if id.id == [0; 16] {
        return Err(OutputError::UnsafePath);
    }
    Ok(DirectoryId::from_parts(id.volume_serial, id.id))
}

pub(super) fn file_size(file: &File) -> Result<u64, OutputError> {
    let mut standard = FileStandard::default();
    query(file, 1, &mut standard)?;
    u64::try_from(standard.end).map_err(|_| OutputError::InvalidPackage)
}

fn open_relative(
    parent: &File,
    name: &OsStr,
    access: u32,
    share: u32,
    directory: bool,
    create: bool,
) -> Result<File, OutputError> {
    let units: Vec<_> = name.encode_wide().collect();
    if units.is_empty()
        || units.len() > 255
        || units.iter().any(|c| matches!(*c, 0 | 47 | 58 | 92))
        || units == [46]
        || units == [46, 46]
    {
        return Err(OutputError::UnsafePath);
    }
    let len = (units.len() * 2) as u16;
    let name = UnicodeString {
        len,
        capacity: len,
        data: units.as_ptr(),
    };
    // 从已持有的父句柄打开单段名，拒绝所有重解析，随后从返回句柄再核对属性。
    let attrs = ObjectAttributes {
        len: size_of::<ObjectAttributes>() as u32,
        root: raw(parent),
        name: &name,
        flags: 0x1040,
        security: null_mut(),
        qos: null_mut(),
    };
    let mut handle = null_mut();
    let mut ios = IoStatus::default();
    let result = unsafe {
        NtCreateFile(
            &mut handle,
            access | SYNCHRONIZE,
            &attrs,
            &mut ios,
            null(),
            if directory { 0 } else { 0x80 },
            share,
            if create { CREATE_NEW } else { OPEN_EXISTING },
            if directory { 1 | 0x20 } else { 0x40 | 0x20 },
            null_mut(),
            0,
        )
    };
    if result < 0 {
        return Err(if result == FILE_NAME_COLLISION && create {
            OutputError::Conflict
        } else {
            status_error(result)
        });
    }
    let file = unsafe { File::from_raw_handle(handle) };
    if let Err(err) = identity(&file, directory) {
        if create {
            delete_owned(&file);
        }
        return Err(err);
    }
    Ok(file)
}

pub(super) fn read_dir(parent: &File, name: &OsStr) -> Result<File, OutputError> {
    open_relative(parent, name, READ_DIR, SHARE_RW, true, false)
}

pub(super) fn read_published(parent: &File, name: &str) -> Result<File, OutputError> {
    let name = OsStr::new(name);
    // 读回与发布方的 DELETE 句柄并存。发布方自己仍扣住删除共享。
    let file = open_relative(parent, name, READ_DIR, 7, true, false)?;
    let record = final_volume_path(&file)?;
    let actual = record
        .rsplit(|c| *c == 92)
        .next()
        .ok_or(OutputError::UnsafePath)?;
    if actual.iter().copied().ne(name.encode_wide()) {
        return Err(OutputError::UnsafePath);
    }
    Ok(file)
}

pub(super) fn read_file(parent: &File, name: &OsStr) -> Result<File, OutputError> {
    open_relative(parent, name, READ_FILE, SHARE_READ, false, false)
}

pub(super) fn create_dir(parent: &File, name: &OsStr) -> Result<File, OutputError> {
    open_relative(parent, name, WRITE_DIR | DELETE, SHARE_RW, true, true)
}

pub(super) fn create_file(parent: &File, name: &OsStr) -> Result<File, OutputError> {
    open_relative(
        parent,
        name,
        READ_FILE | ADD_FILE | DELETE,
        SHARE_READ,
        false,
        true,
    )
}

pub(super) fn open_owned(
    parent: &File,
    name: &OsStr,
    directory: bool,
) -> Result<File, OutputError> {
    let read = if directory { READ_DIR } else { READ_FILE };
    open_relative(parent, name, read | DELETE, SHARE_RW, directory, false)
}

fn final_volume_path(file: &File) -> Result<Vec<u16>, OutputError> {
    let mut buf = vec![0; 32768];
    let n = unsafe { GetFinalPathNameByHandleW(raw(file), buf.as_mut_ptr(), buf.len() as u32, 1) };
    if n == 0 || n as usize >= buf.len() {
        return Err(OutputError::UnsafePath);
    }
    buf.truncate(n as usize);
    Ok(buf)
}

fn exact_spelling(file: &File, supplied: &OsStr) -> Result<(), OutputError> {
    let path = final_volume_path(file)?;
    let actual = path
        .rsplit(|c| *c == 92)
        .next()
        .ok_or(OutputError::UnsafePath)?;
    let supplied: Vec<u16> = supplied.encode_wide().collect();
    let equal = unsafe {
        CompareStringOrdinal(
            actual.as_ptr(),
            actual.len() as i32,
            supplied.as_ptr(),
            supplied.len() as i32,
            1,
        )
    };
    if equal == 2 {
        Ok(())
    } else {
        Err(OutputError::UnsafePath)
    }
}

pub(super) struct BoundPath {
    // 每一级都钉住目录对象，既阻断换名也保留与受保护根比较的身份链。
    handles: Vec<File>,
    pub(super) ids: Vec<DirectoryId>,
}

impl BoundPath {
    pub(super) fn last(&self) -> &File {
        self.handles.last().expect("volume handle")
    }

    pub(super) fn id(&self) -> &DirectoryId {
        self.ids.last().expect("volume identity")
    }

    pub(super) fn recheck(&self) -> Result<(), OutputError> {
        for (handle, saved) in self.handles.iter().zip(&self.ids) {
            if &identity(handle, true)? != saved {
                return Err(OutputError::UnsafePath);
            }
        }
        Ok(())
    }
}

pub(super) fn bind_path(path: &Path, publish: bool) -> Result<BoundPath, OutputError> {
    let mut components = path.components().peekable();
    let drive = match components.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter as u16,
            _ => return Err(OutputError::UnsafePath),
        },
        _ => return Err(OutputError::UnsafePath),
    };
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(OutputError::UnsafePath);
    }
    let drive_root = [drive, 58, 92, 0];
    let extended_root = wide_nul(OsStr::new(&format!(
        r"\\?\{}:\",
        char::from_u32(drive.into()).unwrap()
    )));
    // 固定本机卷的真实根作为唯一绝对打开；SUBST、网络和重解析部件均不可作为授权锚。
    if unsafe { GetDriveTypeW(drive_root.as_ptr()) } != 3 {
        return Err(OutputError::UnsafePath);
    }
    let access = if publish && components.peek().is_none() {
        WRITE_DIR
    } else {
        READ_DIR
    };
    let handle = unsafe {
        CreateFileW(
            extended_root.as_ptr(),
            access | SYNCHRONIZE,
            SHARE_RW,
            null_mut(),
            3,
            0x0220_0000,
            null_mut(),
        )
    };
    if handle as isize == -1 {
        return Err(io::Error::last_os_error().into());
    }
    let file = unsafe { File::from_raw_handle(handle) };
    let root_name =
        String::from_utf16(&final_volume_path(&file)?).map_err(|_| OutputError::UnsafePath)?;
    if !root_name.starts_with(r"\\?\Volume{")
        || !root_name.ends_with(r"}\")
        || root_name.encode_utf16().count() != 49
    {
        return Err(OutputError::UnsafePath);
    }
    let mut filesystem = [0u16; 16];
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            raw(&file),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            filesystem.as_mut_ptr(),
            filesystem.len() as u32,
        )
    };
    let end = filesystem
        .iter()
        .position(|c| *c == 0)
        .unwrap_or(filesystem.len());
    if ok == 0
        || !matches!(
            String::from_utf16_lossy(&filesystem[..end]).as_str(),
            "NTFS" | "ReFS"
        )
    {
        return Err(OutputError::UnsafePath);
    }

    let root_id = identity(&file, true)?;
    let mut bound = BoundPath {
        handles: vec![file],
        ids: vec![root_id],
    };
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(OutputError::UnsafePath);
        };
        let access = if publish && components.peek().is_none() {
            WRITE_DIR
        } else {
            READ_DIR
        };
        let next = open_relative(bound.last(), name, access, SHARE_RW, true, false)?;
        exact_spelling(&next, name)?;
        let id = identity(&next, true)?;
        if id.volume_serial != bound.ids[0].volume_serial {
            return Err(OutputError::UnsafePath);
        }
        bound.handles.push(next);
        bound.ids.push(id);
    }
    Ok(bound)
}

pub(super) fn directory_entries(
    dir: &File,
    limit: usize,
) -> Result<Vec<(OsString, bool)>, OutputError> {
    let mut aligned = [0u64; 4096];
    let buf = unsafe {
        std::slice::from_raw_parts_mut(aligned.as_mut_ptr().cast::<u8>(), size_of::<[u64; 4096]>())
    };
    let mut entries = Vec::new();
    let mut class = 15;
    loop {
        let ok = unsafe {
            GetFileInformationByHandleEx(raw(dir), class, buf.as_mut_ptr().cast(), buf.len() as u32)
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            return if err.raw_os_error() == Some(18) {
                Ok(entries)
            } else {
                Err(err.into())
            };
        }
        class = 14;
        // FILE_FULL_DIR_INFO 的可变 UTF-16 文件名自偏移 68 起，不以 NUL 结尾。
        let mut offset = 0;
        loop {
            let row = buf
                .get(offset..)
                .filter(|b| b.len() >= 68)
                .ok_or(OutputError::UnsafePath)?;
            let uint = |at| u32::from_ne_bytes(row[at..at + 4].try_into().unwrap());
            let next = uint(0) as usize;
            let attrs = uint(56);
            let length = uint(60) as usize;
            if length == 0 || length % 2 != 0 || length > 510 || (next != 0 && next < 68 + length) {
                return Err(OutputError::UnsafePath);
            }
            let name = row.get(68..68 + length).ok_or(OutputError::UnsafePath)?;
            let name: Vec<_> = name
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            if name != [46] && name != [46, 46] {
                if attrs & REPARSE != 0 || entries.len() == limit {
                    return Err(OutputError::UnsafePath);
                }
                entries.push((OsString::from_wide(&name), attrs & DIRECTORY != 0));
            }
            if next == 0 {
                break;
            }
            offset += next;
        }
    }
}

pub(super) fn flush_directory(file: &File) -> Result<(), OutputError> {
    if unsafe { FlushFileBuffers(raw(file)) } != 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    // Windows 文件系统可拒绝刷新目录句柄；已明确刷新 payload。
    if matches!(err.raw_os_error(), Some(1 | 5 | 6 | 50 | 87)) {
        Ok(())
    } else {
        Err(err.into())
    }
}

pub(super) fn delete_owned(file: &File) {
    let mut deleting = 1u8;
    let mut ios = IoStatus::default();
    unsafe {
        NtSetInformationFile(
            raw(file),
            &mut ios,
            (&mut deleting as *mut u8).cast(),
            1,
            13,
        );
    }
}

pub(super) fn rename_no_replace(file: &File, parent: &File, leaf: &str) -> Result<(), OutputError> {
    let name: Vec<_> = leaf.encode_utf16().collect();
    let start = offset_of!(RenameInfo, name);
    let len = (start + name.len() * 2).max(size_of::<RenameInfo>());
    let mut storage = vec![0u64; len.div_ceil(size_of::<u64>())];
    let info = storage.as_mut_ptr().cast::<RenameInfo>();
    let mut ios = IoStatus::default();
    let status = unsafe {
        (*info).replace = 0;
        (*info).root = raw(parent);
        (*info).len = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            storage.as_mut_ptr().cast::<u8>().add(start).cast(),
            name.len(),
        );
        NtSetInformationFile(raw(file), &mut ios, info.cast(), len as u32, 10)
    };
    if status < 0 {
        Err(if status == FILE_NAME_COLLISION {
            OutputError::Conflict
        } else {
            status_error(status)
        })
    } else {
        Ok(())
    }
}
