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

/* 正常安装路线的 PNG 加工绑定 v2：v1 的回调拿不到 Settings2 原字节，而 Rust cooker 会核这份固定快照。
   v2 按序把 user, request, png, metadata, settings, accept, sink 交给宿主；C++ 从同一保留快照已读的
   settings_bytes 传原字节，宿主不补造 Settings2、不另读活动工程。布局 uint32_t size, version; void* user;
   GgapkPngCookV2 cook（64 位自然对齐 24 字节，version=2）。accept 沿 descriptor,pixels,preimage 的同步处理，
   只可在返回前调用一次；字节视图仅在回调内有效，不得重入 context。同一 context 只允许 v1/v2 之一绑定一次。 */
typedef int32_t (*GgapkPngCookV2)(void *user, Ggh5Bytes request, Ggh5Bytes png, Ggh5Bytes metadata,
                                 Ggh5Bytes settings, Ggh5WebaudioAccept accept, void *sink);
typedef struct { uint32_t size, version; void *user; GgapkPngCookV2 cook; } GgapkPngBrokerV2;
GGA_API int32_t ggapk_bind_v2(GgaContext*, const void*, uint32_t, const GgapkPngBrokerV2*);
#ifdef __cplusplus
}
#endif
