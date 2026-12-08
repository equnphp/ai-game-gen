/* H5 打包组件内部接口；借用同一个固定快照上下文及结果槽。 */
#pragma once
#include "artifact/gg_artifact_v1.h"
#ifdef __cplusplus
extern "C" {
#endif
GGA_API int32_t ggh5_submit_v1(GgaContext*,const void*,uint32_t);

/* H5 WebAudio 私有路线的独立加工绑定。只存在于私有合同，不进入公共头；
   字节视图仅在当前回调内有效，被调方返回前必须复制。cook 只可在返回前同步调用一次 accept，
   不可在回调内重入 context。绑定复制 broker 函数表，user 状态须活到 context 关闭。 */
typedef struct { const uint8_t *data; uint32_t size; } Ggh5Bytes;
typedef int32_t (*Ggh5WebaudioAccept)(void *sink, Ggh5Bytes descriptor, Ggh5Bytes pcm, Ggh5Bytes preimage);
typedef int32_t (*Ggh5WebaudioCook)(void *user, Ggh5Bytes request, Ggh5Bytes wav,
                                    Ggh5Bytes metadata, Ggh5WebaudioAccept accept, void *sink);
/* Windows x64 固定 24 字节布局：size 必须等于 sizeof、version 必须为 1。 */
typedef struct { uint32_t size, version; void *user; Ggh5WebaudioCook cook; } Ggh5WebaudioBrokerV1;
enum {
    GGH5_WEBAUDIO_BIND_OK = 0,
    GGH5_WEBAUDIO_BIND_INVALID = -1,       /* 空指针、size/version 不符 */
    GGH5_WEBAUDIO_BIND_REJECTED = -3,      /* 绑定 JSON 校验失败 */
    GGH5_WEBAUDIO_BIND_NO_MEMORY = -4,
    GGH5_WEBAUDIO_BIND_ALREADY_BOUND = -7  /* 同一 context 只允许绑定一次 */
};
/* 每个 context 在首次 submit 前由 owner 线程成功绑定一次；绑定 JSON 恰含 routeId、
   targetRulesetHash、installationProjectionHash、buildBindingHash、compilerBuild、profileHash、cookerBuild。
   失败不进入音频分支，也不使用消息结果槽。 */
GGA_API int32_t ggh5_webaudio_bind_v1(GgaContext*,const void*,uint32_t,const Ggh5WebaudioBrokerV1*);
#ifdef __cplusplus
}
#endif
