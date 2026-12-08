/* APK 主视口首片的打包组件内部接口；借用同一个固定快照上下文及结果槽。不进入公共头。 */
#pragma once
#include "artifact/gg_artifact_v1.h"
#include "artifact/h5/bridge.h"
#ifdef __cplusplus
extern "C" {
#endif
GGA_API int32_t ggapk_submit_v1(GgaContext*, const void*, uint32_t);

/* PNG 加工沿用 H5 的 broker 约定：字节视图仅在当前回调内有效；cook 只可在返回前同步调用一次 accept，
   不可在回调内重入 context。绑定复制 broker 函数表，user 状态须活到 context 关闭。 */
typedef Ggh5WebaudioBrokerV1 GgapkBrokerV1;
enum {
    GGAPK_BIND_OK = 0,
    GGAPK_BIND_INVALID = -1,       /* 空指针、size/version 不符 */
    GGAPK_BIND_REJECTED = -3,      /* 绑定 JSON 校验失败 */
    GGAPK_BIND_NO_MEMORY = -4,
    GGAPK_BIND_ALREADY_BOUND = -7  /* 同一 context 只允许绑定一次 */
};
/* 每个 context 在首次 submit 前由 owner 线程成功绑定一次；绑定 JSON 恰含 routeId、targetRulesetHash、
   runtimeProfileId、runtimeProfileHash、runtimeBuild、runtimePairHash、compilerBuild、cookerBuild。
   失败不进入 APK 分支，也不使用消息结果槽。 */
GGA_API int32_t ggapk_bind_v1(GgaContext*, const void*, uint32_t, const GgapkBrokerV1*);
#ifdef __cplusplus
}
#endif
