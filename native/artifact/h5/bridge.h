/* H5 打包组件内部接口；借用同一个固定快照上下文及结果槽。 */
#pragma once
#include "artifact/gg_artifact_v1.h"
#ifdef __cplusplus
extern "C" {
#endif
GGA_API int32_t ggh5_submit_v1(GgaContext*,const void*,uint32_t);
#ifdef __cplusplus
}
#endif
