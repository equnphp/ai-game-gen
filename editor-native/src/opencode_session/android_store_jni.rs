//! OpenCodeStoreCallback 的四个 JNI 入口。此层不访问 Core/SQLite，也不决定授权。

use super::{
    android_store_callback::{CallbackOperation, CallbackReply, invoke},
    android_wire as wire,
};
use jni::{
    Env, EnvUnowned, JValue, jni_sig, jni_str,
    objects::{JByteArray, JClass, JObject, JString},
    strings::JNIString,
};
use std::{os::fd::{FromRawFd, OwnedFd}, time::Instant};
use uuid::Uuid;

#[derive(Debug)]
enum NativeError {
    Code(String),
    Jni(jni::errors::Error),
}

impl From<jni::errors::Error> for NativeError {
    fn from(value: jni::errors::Error) -> Self { Self::Jni(value) }
}

type NativeResult<T> = std::result::Result<T, NativeError>;

fn io_exception(env: &mut Env<'_>, code: &str) -> jni::errors::Error {
    if env.exception_check() {
        env.exception_clear();
    }
    match env.throw_new(jni_str!("java/io/IOException"), JNIString::from(code)) {
        Err(error) => error,
        Ok(()) => jni::errors::Error::JavaException,
    }
}

fn native_failure(env: &mut Env<'_>, error: NativeError) -> jni::errors::Error {
    match error {
        NativeError::Code(code) => io_exception(env, &code),
        NativeError::Jni(jni::errors::Error::JavaException) => jni::errors::Error::JavaException,
        NativeError::Jni(_) => io_exception(env, wire::UNAVAILABLE),
    }
}

struct HostErrorPolicy;
impl<T: Default, E: std::error::Error> jni::errors::ErrorPolicy<T, E> for HostErrorPolicy {
    type Captures<'unowned_env_local: 'native_method, 'native_method> = ();
    fn on_error<'unowned_env_local: 'native_method, 'native_method>(
        env: &mut Env<'unowned_env_local>,
        _capture: &mut Self::Captures<'unowned_env_local, 'native_method>,
        _error: E,
    ) -> jni::errors::Result<T> {
        if env.exception_check() {
            return Ok(T::default());
        }
        io_exception(env, wire::UNAVAILABLE);
        Ok(T::default())
    }

    fn on_panic<'unowned_env_local: 'native_method, 'native_method>(
        env: &mut Env<'unowned_env_local>,
        _capture: &mut Self::Captures<'unowned_env_local, 'native_method>,
        payload: Box<dyn std::any::Any + Send + 'static>,
    ) -> jni::errors::Result<T> {
        drop(payload);
        if env.exception_check() {
            return Ok(T::default());
        }
        io_exception(env, wire::UNAVAILABLE);
        Ok(T::default())
    }
}

fn callback_id(env: &mut Env<'_>, handle: &JString<'_>) -> NativeResult<Uuid> {
    if handle.is_null() {
        return Err(NativeError::Code(wire::INVALID_REQUEST.into()));
    }
    let text = handle.try_to_string(env)?;
    Uuid::parse_str(&text).map_err(|_| NativeError::Code(wire::INVALID_REQUEST.into()))
}

fn request_bytes(env: &mut Env<'_>, request: &JByteArray<'_>) -> NativeResult<Vec<u8>> {
    if request.is_null() || request.len(env)? > wire::MAX_ENVELOPE {
        return Err(NativeError::Code(wire::INVALID_REQUEST.into()));
    }
    Ok(env.convert_byte_array(request)?)
}

fn envelope<'local>(
    env: &mut Env<'local>,
    handle: &JString<'local>,
    calling_uid: i32,
    calling_user: i32,
    request: &JByteArray<'local>,
    operation: CallbackOperation,
    candidate: Option<OwnedFd>,
) -> NativeResult<JByteArray<'local>> {
    let id = callback_id(env, handle)?;
    let bytes = request_bytes(env, request)?;
    let reply = invoke(&id, calling_uid, calling_user, operation, bytes, candidate)
        .map_err(NativeError::Code)?;
    Ok(env.byte_array_from_slice(&reply.envelope)?)
}

fn candidate_fd(env: &mut Env<'_>, candidate: &JObject<'_>) -> NativeResult<Option<OwnedFd>> {
    if candidate.is_null() {
        return Ok(None);
    }
    let detached = env.call_method(candidate, jni_str!("detachFd"), jni_sig!("()I"), &[]);
    let raw = match detached.and_then(|value| value.i()) {
        Ok(raw) if raw >= 0 => raw,
        error => {
            if env.exception_check() {
                env.exception_clear();
            }
            let _ = env.call_method(candidate, jni_str!("close"), jni_sig!("()V"), &[]);
            return Err(error.err().unwrap_or(jni::errors::Error::NullPtr("candidate")).into());
        }
    };
    // 从这里起由 OwnedFd 独占关闭，Java 的再次 close 不会重复释放。
    Ok(Some(unsafe { OwnedFd::from_raw_fd(raw) }))
}

fn checkout_reply<'local>(
    env: &mut Env<'local>,
    handle: &JString<'local>,
    calling_uid: i32,
    calling_user: i32,
    request: &JByteArray<'local>,
) -> NativeResult<JObject<'local>> {
    let id = callback_id(env, handle)?;
    let bytes = request_bytes(env, request)?;
    let reply: CallbackReply = invoke(&id, calling_uid, calling_user, CallbackOperation::Checkout, bytes, None)
        .map_err(NativeError::Code)?;
    let class = env.find_class(jni_str!("com/aimeta/gamegen/opencode/store/v1/OpenCodeCheckoutReply"))?;
    let value = env.new_object(&class, jni_sig!("()V"), &[])?;
    let envelope = env.byte_array_from_slice(&reply.envelope)?;
    // jni 的安全 set_field 将数组类型视为 Array；先用类和 [B] 签名核字段，
    // 再将已确认的 JByteArray 写入该字段，避免普通 Object 的类型误判。
    let envelope_field = env.get_field_id(&class, jni_str!("envelope"), jni_sig!("[B"))?;
    unsafe { env.set_field_unchecked(&value, &envelope_field, JValue::Object(&envelope))? };
    let reply_deadline = reply.deadline();
    if let Some(image) = reply.image {
        let bytes = env.byte_array_from_slice(&image)?;
        let remaining = reply_deadline.saturating_duration_since(Instant::now());
        let timeout = remaining.as_millis().clamp(1, 15000) as i32;
        let callback_class = env.find_class(jni_str!("com/aimeta/gamegen/OpenCodeStoreCallback"))?;
        let descriptor = env.call_static_method(
            &callback_class,
            jni_str!("createReadPipe"),
            jni_sig!("([BI)Landroid/os/ParcelFileDescriptor;"),
            &[JValue::Object(&bytes), JValue::Int(timeout)],
        )?.l()?;
        env.set_field(&value, jni_str!("image"), jni_sig!("Landroid/os/ParcelFileDescriptor;"), JValue::Object(&descriptor))?;
    }
    Ok(value)
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_OpenCodeStoreCallback_nativeConfirm<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    handle: JString<'caller>,
    calling_uid: i32,
    calling_user: i32,
    request: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned.with_env(|env| -> jni::errors::Result<_> {
        envelope(env, &handle, calling_uid, calling_user, &request, CallbackOperation::Confirm, None)
            .map_err(|error| native_failure(env, error))
    }).resolve::<HostErrorPolicy>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_OpenCodeStoreCallback_nativeCheckout<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    handle: JString<'caller>,
    calling_uid: i32,
    calling_user: i32,
    request: JByteArray<'caller>,
) -> JObject<'caller> {
    unowned.with_env(|env| -> jni::errors::Result<_> {
        checkout_reply(env, &handle, calling_uid, calling_user, &request)
            .map_err(|error| native_failure(env, error))
    }).resolve::<HostErrorPolicy>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_OpenCodeStoreCallback_nativePublish<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    handle: JString<'caller>,
    calling_uid: i32,
    calling_user: i32,
    request: JByteArray<'caller>,
    candidate: JObject<'caller>,
) -> JByteArray<'caller> {
    unowned.with_env(|env| -> jni::errors::Result<_> {
        let candidate = candidate_fd(env, &candidate).map_err(|error| native_failure(env, error))?;
        envelope(env, &handle, calling_uid, calling_user, &request, CallbackOperation::Publish, candidate)
            .map_err(|error| native_failure(env, error))
    }).resolve::<HostErrorPolicy>()
}

#[unsafe(no_mangle)]
extern "system" fn Java_com_aimeta_gamegen_OpenCodeStoreCallback_nativeRelease<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    handle: JString<'caller>,
    calling_uid: i32,
    calling_user: i32,
    request: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned.with_env(|env| -> jni::errors::Result<_> {
        envelope(env, &handle, calling_uid, calling_user, &request, CallbackOperation::Release, None)
            .map_err(|error| native_failure(env, error))
    }).resolve::<HostErrorPolicy>()
}
