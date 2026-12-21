//! 仅从编辑器活动取得一次性配置和授权，仪表探针或隔离进程不能创建用户同意。
use super::*;
use serde_json::Value;

impl AndroidBinderHost {
    pub(crate) fn range_consent(&self, data: &Value) -> Result<Vec<u8>> {
        let target = self.consent_activity.as_ref().ok_or(wire::UNAVAILABLE)?;
        let prompt = serde_json::to_string(data).map_err(|_| wire::INVALID_REQUEST)?;
        let answer = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<_> {
                let result = (|| -> jni::errors::Result<Option<Vec<u8>>> {
                    let loader = env
                        .call_method(
                            &self.context,
                            jni_str!("getClassLoader"),
                            jni_sig!("()Ljava/lang/ClassLoader;"),
                            &[],
                        )?
                        .l()?;
                    let name = env.new_string("com.aimeta.gamegen.OpenCodeRangeConsent")?;
                    let class = env
                        .call_method(
                            &loader,
                            jni_str!("loadClass"),
                            jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
                            &[JValue::Object(&name)],
                        )?
                        .l()?;
                    let class = env.cast_local::<JClass>(class)?;
                    let prompt = env.new_string(&prompt)?;
                    let result = env
                        .call_static_method(
                            &class,
                            jni_str!("ask"),
                            jni_sig!("(Ljava/lang/ref/WeakReference;Ljava/lang/String;)[B"),
                            &[JValue::Object(target), JValue::Object(&prompt)],
                        )?
                        .l()?;
                    if result.is_null() {
                        return Ok(None);
                    }
                    let array = env.cast_local::<JByteArray>(result)?;
                    if array.len(env)? > 32768 {
                        return Ok(None);
                    }
                    env.convert_byte_array(&array).map(Some)
                })();
                // 清除 Activity 销毁或 JNI 加载错误，不能把含配置的异常传到日志。
                if env.exception_check() {
                    env.exception_clear();
                }
                result
            })
            .map_err(|_| wire::UNAVAILABLE)?;
        answer.ok_or_else(|| "OPENCODE_MODEL_CANCELLED".into())
    }
}
