// APK 游戏包导出：组装器绑定、进程内 PNG 加工适配与各自的测试；模块加载和身份验证由调用方负责。
pub(crate) mod assembler;
// 进程内 PNG 加工：把 v2 Cook 回调的四份字节原样交给 gg-image-cooker 库。
// 进程内 PNG 加工只在 Android 正式链接；其它平台仅测试期使用同一库跑负例与固定向量。
#[cfg(any(target_os = "android", test))]
pub(crate) mod png_cook;
#[cfg(test)]
mod assembler_tests;
#[cfg(test)]
mod png_cook_tests;
// 导出作业的持久化：与 H5 共用 jobs-v1 作业库，七个阶段记在 job_stages.stage_id。
pub(crate) mod jobs;
// 发布页与导出作业之间的事件和事实类型，路线中立。
pub(crate) mod view;
// 把预检、编译、投影与组装串成一个作业的 worker。
pub(crate) mod worker;
#[cfg(test)]
mod jobs_tests;
pub(crate) mod game_site;
#[cfg(test)]
mod game_site_tests;
#[cfg(test)]
mod worker_tests;
pub(crate) mod installation_index;
#[cfg(test)]
mod installation_index_tests;
#[cfg(target_os = "android")]
pub(crate) mod installation_android;
#[cfg(target_os = "android")]
pub(crate) mod host_android;
#[cfg(target_os = "android")]
pub(crate) mod runner;
