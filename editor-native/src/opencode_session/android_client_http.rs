//! 受管模型的唯一 JNI 传输出口。仅从已认领本轮调用的宿主后台线程进入，不持有存储事务。
//! Java 负责 TLS、禁止重定向及有界读写；这里不寻找配置、不拼接端点、不回显异常或重试。

use super::*;
use crate::opencode_session::android_chat_endpoint::{
    ChatEndpoint, MAX_RESPONSE, MODEL_TIMEOUT_MS,
};

impl AndroidBinderHost {
    pub(crate) fn post_model(&self, config: &ChatEndpoint, body: &[u8]) -> Result<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_millis(u64::from(MODEL_TIMEOUT_MS));
        // 只接受本配置 input() 留下的同一份规范字节。任何错误均不恢复本对象的发送资格。
        config.claim_http_post(body)?;
        let result = self.vm.attach_current_thread(|env| {
            // attach_current_thread 提供本次调用的局部引用帧。即使类加载、分配数组、类型核验
            // 或响应复制失败，也要在返回复用线程前清除异常，不透传异常对象、响应或地址。
            let result = self.invoke_model_http(env, config, body, deadline);
            if env.exception_check() {
                env.exception_clear();
                return Err(TransportError(wire::UNAVAILABLE));
            }
            result
        });
        remaining(deadline)?;
        result.map_err(|error| error.0.to_owned())
    }

    fn invoke_model_http(
        &self,
        env: &mut Env<'_>,
        config: &ChatEndpoint,
        body: &[u8],
        deadline: Instant,
    ) -> std::result::Result<Vec<u8>, TransportError> {
        // 后台 Rust 线程只能经宿主应用的类加载器取到随 APK 安装的固定传输类。
        let loader = env
            .call_method(
                &self.context,
                jni_str!("getClassLoader"),
                jni_sig!("()Ljava/lang/ClassLoader;"),
                &[],
            )?
            .l()?;
        let name = env.new_string("com.aimeta.gamegen.OpenCodeModelHttp")?;
        let class = env
            .call_method(
                &loader,
                jni_str!("loadClass"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
                &[JValue::Object(&name)],
            )?
            .l()?;
        let class = env.cast_local::<JClass>(class)?;
        let endpoint = env.new_string(&config.endpoint)?;
        let key = env.new_string(&config.api_key)?;
        let bytes = env.byte_array_from_slice(body)?;

        // Java 到期后最多再等待 1000ms 回收网络线程。启动、准备参数及回收共用 30s 预算。
        let left = deadline
            .saturating_duration_since(Instant::now())
            .as_millis();
        let timeout = left.saturating_sub(1000) as i32;
        if timeout <= 0 {
            return Err(TransportError(wire::TIMEOUT));
        }
        let response = env
            .call_static_method(
                &class,
                jni_str!("post"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;[BI)[B"),
                &[
                    JValue::Object(&endpoint),
                    JValue::Object(&key),
                    JValue::Object(&bytes),
                    JValue::Int(timeout),
                ],
            )
            .map_err(|_| model_error(env))?
            .l()?;
        if response.is_null() {
            return Err(TransportError(wire::UNAVAILABLE));
        }
        let raw = env.cast_local::<JByteArray>(response)?;
        match raw.len(env)? {
            0 => Err(TransportError(wire::INVALID_REQUEST)),
            n if n > MAX_RESPONSE => Err(TransportError(wire::LIMIT)),
            _ => Ok(env.convert_byte_array(&raw)?),
        }
    }
}

fn model_error(env: &mut Env<'_>) -> TransportError {
    // 只映射本项目传输层定义的少量固定错误，绝不把 Throwable 或其文本放入日志和返回值。
    let thrown = env.exception_occurred();
    env.exception_clear();
    let code = thrown.and_then(|exception| {
        let value = env
            .call_method(
                &exception,
                jni_str!("getMessage"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )
            .ok()?
            .l()
            .ok()?;
        if value.is_null() {
            return None;
        }
        let length = env
            .call_method(&value, jni_str!("length"), jni_sig!("()I"), &[])
            .ok()?
            .i()
            .ok()?;
        if !(1..=32).contains(&length) {
            return None;
        }
        let message = env.cast_local::<JString>(value).ok()?;
        message.try_to_string(env).ok()
    });
    TransportError(match code.as_deref() {
        Some("E_TIMEOUT") => wire::TIMEOUT,
        Some("E_BODY_TOO_LARGE" | "E_RESPONSE_TOO_LARGE") => wire::LIMIT,
        Some("E_PARAM_ENDPOINT" | "E_PARAM_API_KEY" | "E_PARAM_BODY" | "E_PARAM_TIMEOUT") => {
            "OPENCODE_MODEL_GRANT_INVALID"
        }
        _ => "OPENCODE_MODEL_UNAVAILABLE",
    })
}
