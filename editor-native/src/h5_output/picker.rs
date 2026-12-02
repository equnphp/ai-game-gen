use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null_mut;

use super::OutputError;

type Raw = *mut c_void;
type HResult = i32;

#[repr(C)]
struct Guid {
    first: u32,
    second: u16,
    third: u16,
    tail: [u8; 8],
}

const FILE_OPEN_DIALOG: Guid = Guid {
    first: 0xdc1c5a9c,
    second: 0xe88a,
    third: 0x4dde,
    tail: [0xa5, 0xa1, 0x60, 0xf8, 0x2a, 0x20, 0xae, 0xf7],
};
const FILE_OPEN_DIALOG_INTERFACE: Guid = Guid {
    first: 0xd57c7288,
    second: 0xd4ad,
    third: 0x4768,
    tail: [0xbe, 0x02, 0x9d, 0x96, 0x95, 0x32, 0xd9, 0x60],
};
const CANCELLED: i32 = 0x8007_04c7u32 as i32;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: Raw, flags: u32) -> HResult;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const Guid,
        outer: Raw,
        context: u32,
        iid: *const Guid,
        result: *mut Raw,
    ) -> HResult;
    fn CoTaskMemFree(pointer: Raw);
}

fn result(code: HResult) -> Result<(), OutputError> {
    if code < 0 {
        Err(OutputError::Picker(code))
    } else {
        Ok(())
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

struct Interface(Raw);
impl Interface {
    fn slot(&self, index: usize) -> Raw {
        // COM 对象的第一个指针为对应接口的虚表。
        unsafe { *(*self.0.cast::<*const Raw>()).add(index) }
    }
}
impl Drop for Interface {
    fn drop(&mut self) {
        let release: unsafe extern "system" fn(Raw) -> u32 =
            unsafe { std::mem::transmute(self.slot(2)) };
        unsafe { release(self.0) };
    }
}

struct ShellString(*mut u16);
impl Drop for ShellString {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(self.0.cast()) };
    }
}

pub(super) fn select(hwnd: isize, leaf: &str) -> Result<Option<PathBuf>, OutputError> {
    // 主线程上的模态 Native Folder Picker。Show 返回取消时不创建任何文件或授权。
    result(unsafe { CoInitializeEx(null_mut(), 2 | 4) })?;
    let _apartment = Apartment;
    let mut returned = null_mut();
    result(unsafe {
        CoCreateInstance(
            &FILE_OPEN_DIALOG,
            null_mut(),
            1,
            &FILE_OPEN_DIALOG_INTERFACE,
            &mut returned,
        )
    })?;
    if returned.is_null() {
        return Err(OutputError::UnsafePath);
    }
    let dialog = Interface(returned);
    let get_options: unsafe extern "system" fn(Raw, *mut u32) -> HResult =
        unsafe { std::mem::transmute(dialog.slot(10)) };
    let set_options: unsafe extern "system" fn(Raw, u32) -> HResult =
        unsafe { std::mem::transmute(dialog.slot(9)) };
    let set_title: unsafe extern "system" fn(Raw, *const u16) -> HResult =
        unsafe { std::mem::transmute(dialog.slot(17)) };
    let show: unsafe extern "system" fn(Raw, isize) -> HResult =
        unsafe { std::mem::transmute(dialog.slot(3)) };

    let mut options = 0;
    result(unsafe { get_options(dialog.0, &mut options) })?;
    let supported = 0x08 | 0x20 | 0x40 | 0x0800 | 0x0010_0000;
    result(unsafe { set_options(dialog.0, options | supported) })?;
    let title: Vec<u16> = format!("选择 H5 开发包父目录（将新建 {leaf}）")
        .encode_utf16()
        .chain([0])
        .collect();
    result(unsafe { set_title(dialog.0, title.as_ptr()) })?;
    let status = unsafe { show(dialog.0, hwnd) };
    if status == CANCELLED {
        return Ok(None);
    }
    result(status)?;

    let get_result: unsafe extern "system" fn(Raw, *mut Raw) -> HResult =
        unsafe { std::mem::transmute(dialog.slot(20)) };
    let mut completed = null_mut();
    result(unsafe { get_result(dialog.0, &mut completed) })?;
    if completed.is_null() {
        return Err(OutputError::UnsafePath);
    }
    let item = Interface(completed);
    let display_name: unsafe extern "system" fn(Raw, u32, *mut *mut u16) -> HResult =
        unsafe { std::mem::transmute(item.slot(5)) };
    let mut name = ShellString(null_mut());
    result(unsafe { display_name(item.0, 0x8005_8000, &mut name.0) })?;
    if name.0.is_null() {
        return Err(OutputError::UnsafePath);
    }
    let len = (0..32768)
        .find(|&i| unsafe { *name.0.add(i) == 0 })
        .ok_or(OutputError::UnsafePath)?;
    Ok(Some(PathBuf::from(OsString::from_wide(unsafe {
        std::slice::from_raw_parts(name.0, len)
    }))))
}
