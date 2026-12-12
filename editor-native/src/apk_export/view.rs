//! APK 发布页与导出作业之间的事件和事实类型；不依赖 Android 专有模块，可在各平台编译和自测。
use serde_json::Value;

type Result<T> = std::result::Result<T, String>;

/// 后台作业发给窗口线程的事件；窗口线程每帧取空队列。
#[derive(Clone, Debug)]
pub(crate) enum Event {
    /// 作业已登记、快照已固定，开始执行阶段。
    Started { job: String, revision: String },
    Stage { job: String, stage: &'static str, state: &'static str },
    /// 快照已固定但作业未能登记：窗口线程请 Core 释放这个 consumer。
    Release { consumer: String },
    /// 全部阶段结束或某阶段失败；值为阶段清单与结果，供产物详情页展示。
    Finished { job: String, result: Result<Value> },
}

/// 一次导出作业在界面上的进度；最终清单来自作业库记录。
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Run {
    pub job: String,
    /// 与导出作业绑定的快照修订，登记前失败时没有此值。
    pub revision: Option<String>,
    pub stages: Vec<(&'static str, &'static str)>,
    pub result: Option<Result<Value>>,
}

/// 本机签名身份的只读状态。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Signing {
    #[default]
    Unknown,
    Absent,
    Pending,
    Ready(String),
    Error(String),
}

/// 发布页的 APK 目标事实：目标文档、签名身份与安装代次。
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Facts {
    /// target=apk 的 project.export@2 文档：(文档 id, 版本 id, 正文)。
    pub target: Option<(String, String, Value)>,
    pub signing: Signing,
    /// 安装代次固定结果；None 表示当前平台不提供或本次尚未检查。
    pub installation: Option<Result<String>>,
}
