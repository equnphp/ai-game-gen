//! 受信 Windows 宿主向只读/生命周期客户端提供同一服务代次；本类型不启动进程。
use super::{ServiceStoreBinding, VerifiedService, WindowsEndpoint, wire};
use std::net::{SocketAddrV4, TcpStream};
use std::os::windows::io::BorrowedHandle;
use std::time::Instant;

/// 只接受宿主已经持有并核验的进程、Job、配置和随机凭据。
/// 文件、网络、AppContainer 与安装代次的实际隔离仍由启动器负责。
pub struct WindowsVerifiedService<'a> {
    endpoint: WindowsEndpoint<'a>,
    binding: ServiceStoreBinding,
    epoch: String,
    directory: String,
    token: String,
}

impl<'a> WindowsVerifiedService<'a> {
    /// # 安全约束
    /// 调用方必须先完成 OPENCODE.md 规定的安装、最小工作目录、网络过滤、
    /// AppContainer、Job、单写者与模型 broker 检查。这里只把同一组已核身份
    /// 交给 HTTP 适配器，不能从普通 PID、环境变量或全局服务构造可信实例。
    #[allow(unsafe_code)]
    pub unsafe fn from_managed_host(
        binding: ServiceStoreBinding,
        process: BorrowedHandle<'a>,
        job: BorrowedHandle<'a>,
        pid: u32,
        creation_time: u64,
        address: SocketAddrV4,
        run_epoch: &str,
        upstream_directory: &str,
        basic_token: &str,
    ) -> Result<Self, String> {
        binding.validate()?;
        if !wire::uuid(run_epoch) {
            return Err("OPENCODE_RUN_EPOCH_INVALID".into());
        }
        if upstream_directory.is_empty()
            || upstream_directory.encode_utf16().count() > 32_768
            || upstream_directory.contains('\0')
        {
            return Err("OPENCODE_SESSION_DIRECTORY_REQUIRED".into());
        }
        if basic_token.is_empty()
            || basic_token.len() > 1024
            || !basic_token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
        {
            return Err("OPENCODE_HTTP_BASIC_INVALID".into());
        }
        Ok(Self {
            endpoint: unsafe {
                WindowsEndpoint::from_managed_host(process, job, pid, creation_time, address)?
            },
            binding,
            epoch: run_epoch.into(),
            directory: upstream_directory.into(),
            token: basic_token.into(),
        })
    }
}

impl VerifiedService for WindowsVerifiedService<'_> {
    fn binding(&self) -> &ServiceStoreBinding {
        &self.binding
    }

    fn run_epoch(&self) -> &str {
        &self.epoch
    }

    fn address(&self) -> SocketAddrV4 {
        // 只读适配器在实际建连前会再次核对相同地址。
        self.verified_address()
    }

    fn upstream_directory(&self) -> &str {
        &self.directory
    }

    fn connect_verified(&self, deadline: Instant) -> Result<TcpStream, String> {
        self.endpoint.connect_verified(deadline)
    }

    fn basic_token(&self) -> &str {
        &self.token
    }
}

impl WindowsVerifiedService<'_> {
    fn verified_address(&self) -> SocketAddrV4 {
        self.endpoint.address()
    }
}
