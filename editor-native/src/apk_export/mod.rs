// APK 游戏包导出：组装器绑定、进程内 PNG 加工适配与各自的测试；模块加载和身份验证由调用方负责。
pub(crate) mod assembler;
// 进程内 PNG 加工：把 v2 Cook 回调的四份字节原样交给 gg-image-cooker 库。
pub(crate) mod png_cook;
#[cfg(test)]
mod assembler_tests;
#[cfg(test)]
mod png_cook_tests;
pub(crate) mod game_site;
#[cfg(test)]
mod game_site_tests;
