//! Android 受管会话首片。Java 持有 Binder 和安装绑定，Rust 核对协议与管道后才交付消息。

use super::android_wire as wire;
use super::{
    Result,
    android_journal::{AndroidCreateJournal, Dispatch, identity},
};
use jni::{
    Env, JValue, JavaVM, jni_sig, jni_str,
    objects::{JByteArray, JClass, JObject, JString},
    refs::Global,
};
use std::{
    fs::File,
    io::{self, Read},
    mem::MaybeUninit,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};
use uuid::Uuid;
use winit::platform::android::activity::AndroidApp;

const PROBE_TIME: Duration = Duration::from_secs(2);
const CALL_TIME: Duration = Duration::from_secs(15);
const CHECK_CONNECTION_EVERY: Duration = Duration::from_millis(100);
const PIPEFS_MAGIC: u64 = 0x50495045;

/// 从 GameActivity 捕获类加载器和 Context。connect 与会话方法在后台 worker 上调用。
pub struct AndroidBinderHost {
    // 只为用户主动发送时的系统确认框持有弱引用，切换 Activity 不得沿用旧同意。
    consent_activity: Option<Global<JObject<'static>>>,
    pub(super) vm: JavaVM,
    pub(super) context: Global<JObject<'static>>,
    pub(super) client_class: Global<JClass<'static>>,
    pub(super) callback_class: std::sync::Arc<Global<JClass<'static>>>,
}

impl AndroidBinderHost {
    pub fn from_activity(app: &AndroidApp) -> Result<Self> {
        // 只在附加线程借用 GameActivity 持有的引用，保留应用 Context，不延长 Activity 生命周期。
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let (context, target) = vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            let raw = app.activity_as_ptr().cast();
            let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
            let context = env.call_method(
                activity.as_ref(), jni_str!("getApplicationContext"),
                jni_sig!("()Landroid/content/Context;"), &[],
            )?.l()?;
            let weak = env.new_object(jni_str!("java/lang/ref/WeakReference"),
                jni_sig!("(Ljava/lang/Object;)V"), &[JValue::Object(activity.as_ref())])?;
            Ok((env.new_global_ref(&context)?,env.new_global_ref(&weak)?))
        }).map_err(|_| wire::UNAVAILABLE)?;
        let mut host = Self::from_context(vm, context)?;
        host.consent_activity = Some(target);
        Ok(host)
    }

    /// 同一 APK 的 instrumentation 入口也使用此构造；不缓存 Activity 或测试 Context。
    pub(super) fn from_context(vm: JavaVM, context: Global<JObject<'static>>) -> Result<Self> {
        let (client_class, callback_class) = vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            let loader = env.call_method(
                &context, jni_str!("getClassLoader"), jni_sig!("()Ljava/lang/ClassLoader;"), &[],
            )?.l()?;
            let name = env.new_string("com.aimeta.gamegen.OpenCodeBinderClient")?;
            let class = env.call_method(
                &loader, jni_str!("loadClass"), jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
                &[JValue::Object(&name)],
            )?.l()?;
            let client_class = env.new_global_ref(&env.cast_local::<JClass>(class)?)?;
            let callback_name = env.new_string("com.aimeta.gamegen.OpenCodeStoreCallback")?;
            let callback_class = env.call_method(
                &loader, jni_str!("loadClass"), jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
                &[JValue::Object(&callback_name)],
            )?.l()?;
            let callback_class = env.new_global_ref(&env.cast_local::<JClass>(callback_class)?)?;
            Ok((client_class, callback_class))
        }).map_err(|_| wire::UNAVAILABLE)?;
        Ok(Self { vm, context, consent_activity: None, client_class, callback_class: std::sync::Arc::new(callback_class) })
    }

    /// 主体登记使用系统 noBackup 目录，不能从工程路径推导，也不能随系统备份迁往另一设备。
    pub(crate) fn scope_root(&self) -> Result<std::path::PathBuf> {
        self.vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            let file=env.call_method(&self.context,jni_str!("getNoBackupFilesDir"),
                jni_sig!("()Ljava/io/File;"),&[])?.l()?;
            let path=env.call_method(&file,jni_str!("getCanonicalPath"),
                jni_sig!("()Ljava/lang/String;"),&[])?.l()?;
            let path=env.cast_local::<JString>(path)?.try_to_string(env)?;
            Ok(std::path::PathBuf::from(path))
        }).map_err(|_| wire::UNAVAILABLE.into())
    }

    pub(crate) fn read_installation(&self) -> Result<wire::ServiceInstallation> {
        wire::parse_installation(&self.installation_asset(false)?)
    }

    pub(super) fn installation_asset(&self, turn: bool) -> Result<Vec<u8>> {
        self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let method = if turn { jni_str!("readTurnInstallation") } else { jni_str!("readInstallation") };
            let value = env.call_static_method(
                self.callback_class.as_ref(), method,
                jni_sig!("(Landroid/content/Context;)[B"), &[JValue::Object(&self.context)],
            );
            let value = transport_result(env, value)?.l()?;
            let array = env.cast_local::<JByteArray>(value)?;
            Ok(env.convert_byte_array(&array)?)
        }).map_err(|error| error.0.into())
    }

    /// 只选取同一签名安装代的模型扩展。摘要绑定原始安装字节，不能改用规范化 JSON。
    pub(crate) fn check_turn_installation(&self, base: &wire::ServiceInstallation) -> Result<()> {
        let raw = self.installation_asset(false)?;
        if base.channel != wire::Channel::Development || wire::parse_installation(&raw)? != *base {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        validate_turn_installation(&raw, &self.installation_asset(true)?)
    }

    /// 沿用应用自己的 ClassLoader，避免后台原生线程在引导类加载器中找不到回调类。
    pub(super) fn model_callback(&self, id: Uuid) -> Result<Global<JObject<'static>>> {
        self.vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            let loader = env.call_method(
                &self.context, jni_str!("getClassLoader"), jni_sig!("()Ljava/lang/ClassLoader;"), &[],
            )?.l()?;
            let name = env.new_string("com.aimeta.gamegen.OpenCodeModelCallback")?;
            let class = env.call_method(
                &loader, jni_str!("loadClass"), jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
                &[JValue::Object(&name)],
            )?.l()?;
            let class = env.cast_local::<JClass>(class)?;
            let handle = env.new_string(id.to_string())?;
            let callback = env.new_object(&class, jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&handle)])?;
            env.new_global_ref(&callback)
        }).map_err(|_| wire::UNAVAILABLE.into())
    }

    pub(super) fn confirmed_pid(&self, callback: &JObject<'_>) -> Result<u32> {
        let pid = self.vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            env.call_method(callback, jni_str!("confirmedPid"), jni_sig!("()I"), &[])?.i()
        }).map_err(|_| wire::UNAVAILABLE)?;
        if pid <= 0 { return Err(wire::IDENTITY_MISMATCH.into()); }
        Ok(pid as u32)
    }

    pub(super) fn close_model_callback(&self, callback: &JObject<'_>) {
        let _ = self.vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            env.call_method(callback, jni_str!("close"), jni_sig!("()V"), &[])?.v()
        });
    }

    pub(super) fn host_origin(&self) -> Result<super::android_store_binder::CallbackOrigin> {
        let uid = self.vm.attach_current_thread(|env| -> jni::errors::Result<i32> {
            env.call_static_method(jni_str!("android/os/Process"), jni_str!("myUid"), jni_sig!("()I"), &[])?.i()
        }).map_err(|_| wire::UNAVAILABLE)?;
        let uid = u32::try_from(uid).map_err(|_| wire::IDENTITY_MISMATCH)?;
        Ok(super::android_store_binder::CallbackOrigin {
            uid,
            android_user: uid / 100_000,
        })
    }

    pub(super) fn store_callback(&self, id: Uuid) -> Result<Global<JObject<'static>>> {
        self.vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            let handle = env.new_string(id.to_string())?;
            let value = env.new_object(
                self.callback_class.as_ref(), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&handle)],
            )?;
            env.new_global_ref(&value)
        }).map_err(|_| wire::UNAVAILABLE.to_owned())
    }

    pub(super) fn connect_store_transport(
        &self,
        installed: &wire::InstalledBinding,
        runtime_filename: &str,
    ) -> Result<BinderTransport> {
        let client = self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let package = env.new_string(&installed.package_name)?;
            let service = env.new_string(&installed.service_class)?;
            let signer = env.new_string(&installed.signer_sha256)?;
            let runtime = env.new_string(runtime_filename)?;
            let digest = env.new_string(&installed.runtime_artifact_sha256)?;
            let result = env.call_static_method(
                &self.client_class, jni_str!("connectStore"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)Lcom/aimeta/gamegen/OpenCodeBinderClient;"),
                &[JValue::Object(&self.context), JValue::Object(&package), JValue::Object(&service),
                    JValue::Object(&signer), JValue::Object(&runtime), JValue::Object(&digest), JValue::Int(15000)],
            );
            let client = transport_result(env, result)?.l()?;
            Ok(env.new_global_ref(client)?)
        }).map_err(|error| error.0)?;
        Ok(BinderTransport { vm: self.vm.clone(), client, callback_class: Some(std::sync::Arc::clone(&self.callback_class)) })
    }

    /// 安装行与 JNI 文件名均来自 GameGen 已核受管登记。绑定后仍须独立核握手和实时健康。
    pub fn connect(
        &self,
        installed: &wire::InstalledBinding,
        runtime_filename: &str,
        scope: &wire::HandshakeScope,
    ) -> Result<AndroidOfflineSession> {
        let identity = identity(installed, scope)?;
        let nonce = nonce()?;
        let request_id = request_id();
        let handshake = wire::handshake_request(&request_id, scope, &nonce, &installed.binding)?;
        let client = self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let package = env.new_string(&installed.package_name)?;
            let service = env.new_string(&installed.service_class)?;
            let signer = env.new_string(&installed.signer_sha256)?;
            let runtime = env.new_string(runtime_filename)?;
            let digest = env.new_string(&installed.runtime_artifact_sha256)?;
            let result = env.call_static_method(
                &self.client_class,
                jni_str!("connect"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)Lcom/aimeta/gamegen/OpenCodeBinderClient;"),
                &[
                    JValue::Object(&self.context),
                    JValue::Object(&package),
                    JValue::Object(&service),
                    JValue::Object(&signer),
                    JValue::Object(&runtime),
                    JValue::Object(&digest),
                    JValue::Int(15000),
                ],
            );
            let client = transport_result(env, result)?.l()?;
            Ok(env.new_global_ref(client)?)
        }).map_err(|error| error.0)?;
        let transport = BinderTransport {
            vm: self.vm.clone(),
            client,
            callback_class: None,
        };
        let deadline = Instant::now() + PROBE_TIME;
        let reply = transport.call(0, &handshake, deadline)?;
        if reply.fd.is_some() {
            return Err(wire::INVALID_REQUEST.into());
        }
        let epoch =
            wire::check_handshake_reply(&reply.envelope, &request_id, &installed.binding, &nonce)?;
        transport.check_current(deadline)?;
        let mut session = AndroidOfflineSession {
            transport,
            epoch,
            identity,
        };
        session.health()?;
        Ok(session)
    }
}

/// 一个对象对应一条已握手且验健康的连接。&mut self 串行化 Binder 调用和整页读取。
pub struct AndroidOfflineSession {
    transport: BinderTransport,
    epoch: wire::VerifiedEpoch,
    identity: String,
}

impl AndroidOfflineSession {
    pub fn health(&mut self) -> Result<()> {
        let request = wire::health_request(&request_id(), &self.epoch.run_epoch)?;
        match self.exchange(1, request, PROBE_TIME)? {
            (wire::ReplyOutcome::Health, None, _) => Ok(()),
            _ => Err(wire::INVALID_REQUEST.into()),
        }
    }

    /// 首次持久插入才允许创建。连接死亡、超时或重启后的相同请求只对账。
    pub fn create_or_recover(
        &mut self,
        journal: &mut AndroidCreateJournal,
        original_request_id: &str,
        local_session_id: &str,
    ) -> Result<wire::CreateStatusOutcome> {
        use wire::CreateStatusOutcome::{Known, NeedsConfirmation};
        journal.check_binding(&self.identity)?;
        let request = wire::create_session_request(
            original_request_id,
            &self.epoch.run_epoch,
            local_session_id,
        )?;
        self.transport.check_current(Instant::now() + PROBE_TIME)?;
        let upstream_session_id = match journal.begin(original_request_id, local_session_id)? {
            Dispatch::First => match self.exchange(2, request, CALL_TIME) {
                Ok((
                    wire::ReplyOutcome::Created {
                        upstream_session_id,
                    },
                    None,
                    _,
                )) => upstream_session_id,
                _ => return Ok(NeedsConfirmation),
            },
            Dispatch::Reconcile => {
                match self.create_status(original_request_id, local_session_id) {
                    Ok(Known {
                        upstream_session_id,
                    }) => upstream_session_id,
                    _ => return Ok(NeedsConfirmation),
                }
            }
            Dispatch::Known(upstream_session_id) => {
                return Ok(Known {
                    upstream_session_id,
                });
            }
        };
        // 已调用组件时，宿主本地落盘失败也不能返回可再次发送的状态。
        if journal
            .confirm(original_request_id, local_session_id, &upstream_session_id)
            .is_err()
        {
            return Ok(NeedsConfirmation);
        }
        Ok(Known {
            upstream_session_id,
        })
    }

    fn create_status(
        &mut self,
        original_request_id: &str,
        local_session_id: &str,
    ) -> Result<wire::CreateStatusOutcome> {
        let request = wire::get_create_status_request(
            &request_id(),
            &self.epoch.run_epoch,
            local_session_id,
            original_request_id,
        )?;
        match self.exchange(4, request, CALL_TIME)? {
            (wire::ReplyOutcome::CreateStatus(state), None, _) => Ok(state),
            _ => Err(wire::INVALID_REQUEST.into()),
        }
    }

    /// 必须给出宿主私有账本已核对的上游会话，避免以服务新回显替换旧会话归属。
    pub fn read_messages(
        &mut self,
        journal: &AndroidCreateJournal,
        local_session_id: &str,
        limit: u16,
    ) -> Result<Vec<super::ProjectedMessage>> {
        journal.check_binding(&self.identity)?;
        let known_upstream_id = journal.upstream(local_session_id)?;
        let request = wire::read_session_request(
            &request_id(),
            &self.epoch.run_epoch,
            local_session_id,
            &known_upstream_id,
            limit,
        )?;
        let (reply, fd, deadline) = self.exchange(3, request, CALL_TIME)?;
        let wire::ReplyOutcome::Read {
            upstream_session_id,
            page,
        } = reply
        else {
            return Err(wire::INVALID_REQUEST.into());
        };
        if upstream_session_id != known_upstream_id {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        let messages = match (page, fd) {
            (wire::ReadOutcome::Inline { messages }, None) => messages,
            (wire::ReadOutcome::Pipe { bytes, sha256 }, Some(fd)) => {
                let data = self.transport.read_pipe(fd, bytes, deadline)?;
                wire::validate_pipe_messages(&data, bytes, &sha256, limit, &known_upstream_id)?
            }
            _ => return Err(wire::INVALID_REQUEST.into()),
        };
        let visible = super::project_messages(&messages)?;
        self.transport.check_current(deadline)?;
        Ok(visible)
    }

    fn exchange(
        &self,
        method: i32,
        bytes: Vec<u8>,
        timeout: Duration,
    ) -> Result<(wire::ReplyOutcome, Option<OwnedFd>, Instant)> {
        let deadline = Instant::now() + timeout;
        let request = wire::read_request(&bytes)?;
        let reply = self.transport.call(method, &bytes, deadline)?;
        let outcome = wire::check_reply(&reply.envelope, &request)?;
        self.transport.check_current(deadline)?;
        if let wire::ReplyOutcome::Error { code } = outcome {
            if reply.fd.is_some() {
                return Err(wire::INVALID_REQUEST.into());
            }
            return Err(code.code().into());
        }
        Ok((outcome, reply.fd, deadline))
    }
}

pub(super) struct BinderTransport {
    pub(super) vm: JavaVM,
    pub(super) client: Global<JObject<'static>>,
    pub(super) callback_class: Option<std::sync::Arc<Global<JClass<'static>>>>,
}

pub(super) struct BinderReply {
    pub(super) envelope: Vec<u8>,
    pub(super) fd: Option<OwnedFd>,
}

#[derive(Debug)]
struct TransportError(&'static str);

impl From<jni::errors::Error> for TransportError {
    fn from(_: jni::errors::Error) -> Self {
        Self(wire::UNAVAILABLE)
    }
}

fn transport_result<T>(
    env: &mut Env<'_>,
    result: jni::errors::Result<T>,
) -> std::result::Result<T, TransportError> {
    match result {
        Ok(value) => Ok(value),
        Err(jni::errors::Error::JavaException) => {
            // 只读取同一 APK 内 Java transport 的固定代号，其他异常不透传文本。
            let thrown = env.exception_occurred();
            env.exception_clear();
            let code = thrown.and_then(|exception| {
                let text = env
                    .call_method(
                        &exception,
                        jni_str!("getMessage"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )
                    .ok()?
                    .l()
                    .ok()?;
                env.cast_local::<JString>(text)
                    .ok()?
                    .try_to_string(env)
                    .ok()
            });
            if env.exception_check() {
                env.exception_clear();
            }
            Err(TransportError(match code.as_deref() {
                Some(wire::IDENTITY_MISMATCH) => wire::IDENTITY_MISMATCH,
                Some(wire::INVALID_REQUEST) => wire::INVALID_REQUEST,
                Some(wire::BUSY) => wire::BUSY,
                Some(wire::TIMEOUT) => wire::TIMEOUT,
                Some(wire::NOT_FOUND) => wire::NOT_FOUND,
                _ => wire::UNAVAILABLE,
            }))
        }
        Err(error) => Err(error.into()),
    }
}

impl BinderTransport {
    pub(super) fn call(&self, method: i32, bytes: &[u8], deadline: Instant) -> Result<BinderReply> {
        let wait = remaining(deadline)?.as_millis().max(1) as i32;
        let reply =
            self.vm
                .attach_current_thread(|env| -> std::result::Result<_, TransportError> {
                    let request = env.byte_array_from_slice(bytes)?;
                    let result = env.call_method(
                        &self.client,
                        jni_str!("call"),
                        jni_sig!("(I[BI)Lcom/aimeta/gamegen/opencode/ipc/v1/OpenCodeReadReply;"),
                        &[
                            JValue::Int(method),
                            JValue::Object(&request),
                            JValue::Int(wait),
                        ],
                    );
                    let reply = transport_result(env, result)?.l()?;
                    Ok(unpack_reply(env, &reply)?)
                });
        remaining(deadline)?;
        reply.map_err(|error| error.0.into())
    }

    pub(super) fn attach(&self, bytes: &[u8], callback: &JObject<'_>, deadline: Instant) -> Result<Vec<u8>> {
        let wait = remaining(deadline)?.as_millis().max(1) as i32;
        self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let request = env.byte_array_from_slice(bytes)?;
            let result = env.call_method(
                &self.client, jni_str!("attach"),
                jni_sig!("([BLcom/aimeta/gamegen/opencode/store/v1/IOpenCodeImageStore;I)[B"),
                &[JValue::Object(&request), JValue::Object(callback), JValue::Int(wait)],
            );
            let value = transport_result(env, result)?.l()?;
            let array = env.cast_local::<JByteArray>(value)?;
            Ok(env.convert_byte_array(&array)?)
        }).map_err(|error| error.0.into())
    }

    /// 模型回调对象只在 startTurn 上传递。校验原请求后才能跨 JNI 到同一已核安装。
    pub(super) fn turn_call(&self, method: &str, bytes: &[u8], broker: Option<&JObject<'_>>, deadline: Instant) -> Result<Vec<u8>> {
        let wait = remaining(deadline)?.as_millis().clamp(1, 15000) as i32;
        self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let request = env.byte_array_from_slice(bytes)?;
            let result = match (method, broker) {
                ("startTurn", Some(callback)) => env.call_method(
                    &self.client, jni_str!("startTurn"),
                    jni_sig!("([BLcom/aimeta/gamegen/opencode/turn/v1/IOpenCodeModelBroker;I)[B"),
                    &[JValue::Object(&request), JValue::Object(callback), JValue::Int(wait)]),
                ("readTurn", None) => env.call_method(&self.client, jni_str!("readTurn"),
                    jni_sig!("([BI)[B"), &[JValue::Object(&request), JValue::Int(wait)]),
                ("stopTurn", None) => env.call_method(&self.client, jni_str!("stopTurn"),
                    jni_sig!("([BI)[B"), &[JValue::Object(&request), JValue::Int(wait)]),
                _ => return Err(TransportError(wire::INVALID_REQUEST)),
            };
            let value = transport_result(env, result)?.l()?;
            let array = env.cast_local::<JByteArray>(value)?;
            Ok(env.convert_byte_array(&array)?)
        }).map_err(|error| error.0.into())
    }

    pub(super) fn prepare_store(&self, bytes: &[u8], deadline: Instant) -> Result<Vec<u8>> {
        let wait = remaining(deadline)?.as_millis().max(1) as i32;
        self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let request = env.byte_array_from_slice(bytes)?;
            let result = env.call_method(
                &self.client, jni_str!("prepareStore"), jni_sig!("([BI)[B"),
                &[JValue::Object(&request), JValue::Int(wait)],
            );
            let value = transport_result(env, result)?.l()?;
            let array = env.cast_local::<JByteArray>(value)?;
            Ok(env.convert_byte_array(&array)?)
        }).map_err(|error| error.0.into())
    }

    pub(super) fn detach(&self, bytes: &[u8], deadline: Instant) -> Result<Vec<u8>> {
        let wait = remaining(deadline)?.as_millis().max(1) as i32;
        self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let request = env.byte_array_from_slice(bytes)?;
            let result = env.call_method(
                &self.client, jni_str!("detach"), jni_sig!("([BI)[B"),
                &[JValue::Object(&request), JValue::Int(wait)],
            );
            let value = transport_result(env, result)?.l()?;
            let array = env.cast_local::<JByteArray>(value)?;
            Ok(env.convert_byte_array(&array)?)
        }).map_err(|error| error.0.into())
    }

    pub(super) fn verify_image_bytes(&self, bytes: &[u8], image: &[u8], deadline: Instant) -> Result<Vec<u8>> {
        let wait = remaining(deadline)?.as_millis().max(1) as i32;
        self.vm.attach_current_thread(|env| -> std::result::Result<_, TransportError> {
            let image_array = env.byte_array_from_slice(image)?;
            let callback_class = self.callback_class.as_ref().ok_or(TransportError(wire::UNAVAILABLE))?;
            let descriptor = env.call_static_method(
                callback_class.as_ref(), jni_str!("createReadPipe"),
                jni_sig!("([BI)Landroid/os/ParcelFileDescriptor;"),
                &[JValue::Object(&image_array), JValue::Int(wait)],
            );
            let descriptor = match transport_result(env, descriptor) {
                Ok(value) => value.l()?,
                Err(error) => return Err(error),
            };
            let request = env.byte_array_from_slice(bytes)?;
            let result = env.call_method(
                &self.client, jni_str!("verifyImage"),
                jni_sig!("([BLandroid/os/ParcelFileDescriptor;I)[B"),
                &[JValue::Object(&request), JValue::Object(&descriptor), JValue::Int(wait)],
            );
            let response = transport_result(env, result);
            let _ = env.call_method(&descriptor, jni_str!("close"), jni_sig!("()V"), &[]);
            let value = response?.l()?;
            let array = env.cast_local::<JByteArray>(value)?;
            Ok(env.convert_byte_array(&array)?)
        }).map_err(|error| error.0.into())
    }

    pub(super) fn close(&self) {
        let _ = self.vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            env.call_method(&self.client, jni_str!("close"), jni_sig!("()V"), &[])?.v()
        });
    }

    pub(super) fn check_current(&self, deadline: Instant) -> Result<()> {
        remaining(deadline)?;
        let current = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<_> {
                env.call_method(&self.client, jni_str!("isCurrent"), jni_sig!("()Z"), &[])?
                    .z()
            })
            .map_err(|_| wire::UNAVAILABLE)?;
        if !current {
            return Err(wire::STALE_EPOCH.into());
        }
        remaining(deadline)?;
        Ok(())
    }

    pub(super) fn read_pipe(&self, fd: OwnedFd, bytes: usize, deadline: Instant) -> Result<Vec<u8>> {
        read_pipe_checked(fd, bytes, deadline, |deadline| self.check_current(deadline))
    }
}

pub(super) fn read_callback_pipe(fd: OwnedFd, bytes: usize, deadline: Instant) -> Result<Vec<u8>> {
    read_pipe_checked(fd, bytes, deadline, |_| Ok(()))
}

fn read_pipe_checked(
    fd: OwnedFd,
    bytes: usize,
    deadline: Instant,
    mut check: impl FnMut(Instant) -> Result<()>,
) -> Result<Vec<u8>> {
        let raw = fd.as_raw_fd();
        pipe_nonblocking(raw)?;
        let mut stream = File::from(fd);
        let mut output = Vec::with_capacity(bytes);
        let mut buffer = [0u8; 8192];
        let mut poll = libc::pollfd {
            fd: raw,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            check(deadline)?;
            let wait = remaining(deadline)?
                .min(CHECK_CONNECTION_EVERY)
                .as_millis()
                .max(1) as i32;
            // poll 观察真实 EOF；读满预期长度后仍会再读一个字节检查尾随内容。
            let ready = unsafe { libc::poll(&mut poll, 1, wait) };
            if ready == 0
                || (ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted)
            {
                continue;
            }
            if ready < 0 || poll.revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
                return Err(wire::UNAVAILABLE.into());
            }
            let bound = buffer.len().min(bytes - output.len() + 1);
            match stream.read(&mut buffer[..bound]) {
                Ok(0) if output.len() == bytes => return Ok(output),
                Ok(0) => return Err(wire::INVALID_REQUEST.into()),
                Ok(count) if count > bytes - output.len() => return Err(wire::LIMIT.into()),
                Ok(count) => output.extend_from_slice(&buffer[..count]),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(_) => return Err(wire::UNAVAILABLE.into()),
            }
        }
}

impl Drop for BinderTransport {
    fn drop(&mut self) {
        let _ = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<()> {
                env.call_method(&self.client, jni_str!("close"), jni_sig!("()V"), &[])?
                    .v()
            });
    }
}

fn unpack_reply(env: &mut Env<'_>, reply: &JObject<'_>) -> jni::errors::Result<BinderReply> {
    let descriptor = env
        .get_field(
            reply,
            jni_str!("messagePage"),
            jni_sig!("Landroid/os/ParcelFileDescriptor;"),
        )?
        .l()?;
    let fd = if descriptor.is_null() {
        None
    } else {
        let detached = env.call_method(&descriptor, jni_str!("detachFd"), jni_sig!("()I"), &[]);
        let raw = match detached.and_then(|value| value.i()) {
            Ok(raw) if raw >= 0 => raw,
            error => {
                if env.exception_check() {
                    env.exception_clear();
                }
                let _ = env.call_method(&descriptor, jni_str!("close"), jni_sig!("()V"), &[]);
                return Err(error
                    .err()
                    .unwrap_or(jni::errors::Error::NullPtr("Binder FD")));
            }
        };
        // detachFd 把所有权移交给 Rust。此后无论解析结果如何都由 OwnedFd 关闭。
        Some(unsafe { OwnedFd::from_raw_fd(raw) })
    };
    let raw = env
        .get_field(reply, jni_str!("envelope"), jni_sig!("[B"))?
        .l()?;
    let raw = env.cast_local::<JByteArray>(raw)?;
    if raw.len(env)? > wire::MAX_ENVELOPE {
        return Err(jni::errors::Error::WrongObjectType);
    }
    let envelope = env.convert_byte_array(&raw)?;
    Ok(BinderReply { envelope, fd })
}

fn pipe_nonblocking(raw: i32) -> Result<()> {
    // FIFO 类型和 pipefs 一同核验，拒绝普通文件、命名 FIFO 与可写端。
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    let mut fs = MaybeUninit::<libc::statfs>::uninit();
    unsafe {
        let flags = libc::fcntl(raw, libc::F_GETFL);
        if flags < 0
            || flags & libc::O_ACCMODE != libc::O_RDONLY
            || libc::fstat(raw, stat.as_mut_ptr()) != 0
            || stat.assume_init().st_mode & libc::S_IFMT != libc::S_IFIFO
            || libc::fstatfs(raw, fs.as_mut_ptr()) != 0
            || fs.assume_init().f_type != PIPEFS_MAGIC
            || libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) != 0
        {
            return Err(wire::INVALID_REQUEST.into());
        }
    }
    Ok(())
}

fn remaining(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|value| !value.is_zero())
        .ok_or_else(|| wire::TIMEOUT.into())
}

pub(super) fn request_id() -> String {
    Uuid::new_v4().to_string()
}

pub(super) fn nonce() -> Result<String> {
    let mut bytes = [0u8; 32];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(|_| wire::UNAVAILABLE)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
#[path = "android_client_consent.rs"]
mod consent;
#[path = "android_client_http.rs"]
mod http;

// 附加合同与三份 AIDL 的身份在该协议代固定。只从已核 APK 取安装行，不接受工程传入摘要或地址。
pub(super) fn validate_turn_installation(base: &[u8], extension: &[u8]) -> Result<()> {
    use crate::job_store::digest;
    let row = crate::core_host::wire::parse(extension, 32768).map_err(|_| wire::INVALID_REQUEST)?;
    let expected = serde_json::json!({
        "schema":"gg-android-opencode-turn-install/1",
        "installedBindingHash":digest(base),
        "turnSchemaHash":digest(include_bytes!("../../../native/contracts/opencode/android-opencode-model-turn.1/android-turn.schema.json")),
        "turnAidlSha256":"sha256:eee5864ad56dea2f316c5681acd7587793eb5a70fdcea75bee98ba2e6a74787f",
        "supplementSchemaHash":"sha256:111fdf3a4665c230e4e2566c05d86f122f893ffd3ab7398a3d8b992cb74959ec",
        "scopeSchemaHash":"sha256:884b7cd32f2cbb7f0ac576638b171809304d6f8350abf6e4505c87e5c3f35715",
        "workerSchemaHash":digest(include_bytes!("../../../native/contracts/opencode/android-opencode-pie-store.1/worker.schema.json")),
        "storePolicyHash":super::android_store_binder::POLICY_HASH,
        "turnAction":"com.aimeta.gamegen.opencode.action.BIND_TURN_V1",
        "turnDescriptor":"com.aimeta.gamegen.opencode.turn.v1.IOpenCodeTurnSession",
        "brokerDescriptor":"com.aimeta.gamegen.opencode.turn.v1.IOpenCodeModelBroker"
    });
    if row != expected {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    Ok(())
}
