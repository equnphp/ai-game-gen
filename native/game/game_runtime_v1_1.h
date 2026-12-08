/* Game ABI1.1：游戏Runtime独立传输与帧入口，不复用作者Core的指针或权限。 */
#pragma once
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
uint32_t gg_game_abi_version(void); /* 固定 0x00010001。 */
void* gg_game_alloc(uint32_t bytes); /* 1..8388608；失败返回 0。 */
void gg_game_free(void* owned); /* 只接受本分配器存活指针；0 幂等。 */
int32_t gg_game_submit(const void* utf8, uint32_t bytes); /* 同步受理一个有界命令，非异步任务等待。 */
uint32_t gg_game_result_size(void);
int32_t gg_game_result_copy(void* out, uint32_t capacity);
void gg_game_result_release(void);
int32_t gg_game_complete(const void* utf8, uint32_t bytes); /* 入队宿主完成包；禁止重入执行 tick。 */
/* 唯一自定义 JS library import：复制数据后通知宿主，不把 WASM 指针留给异步回调。 */
void gg_host_bridge(const void* utf8, uint32_t bytes);
/* ABI1.1显式帧驱动；frame_hi/lo合成U64，时间为宿主单调毫秒。 */
int32_t gg_game_pump(uint32_t frame_lo,uint32_t frame_hi,double monotonic_ms,uint32_t max_steps);
uint32_t gg_game_pump_flags(void); /* 纯读最近pump状态，不推进World。 */
int32_t gg_game_lifecycle(uint32_t event,double monotonic_ms); /* 1后台、2前台、3输入复位。 */
/*
 * 私有触控桥 gg-game-touch/1：仅供同代可信 Host。既有 Game ABI 入口与 JSON 报文不变，
 * 旧 Host 不调用以下入口即保持原行为；Host 以 gg_game_touch_bridge()==1 探测能力。
 * 报文为 UTF-8 JSON，U64 一律十进制数字符串，坐标为表面 CSS 像素（x 右 y 下）：
 *   frame   {"schema":"gg-game-touch-frame/1","runtimeId","frameId","surfaceGeneration",
 *            "surfaceToLocal":{"a","b","c","d","tx","ty"}}   表面像素→已绘制帧逻辑像素
 *   pointers{"schema":"gg-game-touch-pointers/1","runtimeId","events":[1..64 个
 *            {"surfaceGeneration","pointerId","downSerial","sequence","phase","x","y"}]}
 *            phase=down|move|up|cancel；downSerial 由 Host 按接收顺序分配，sequence 按触点单调。
 *   cancel  {"schema":"gg-game-touch-cancel/1","runtimeId","surfaceGeneration"}
 * frameId 必须是 Host 最近回执 submitted 的渲染帧，相机平面由运行时取自该帧。
 * 三项同步执行，返回：0 成功；-1 报文或参数无效；-2 运行实例不可用；-3 模块已失败；
 * -9 重入；-5 引用的渲染帧尚未绘制；-6 被运行时拒绝；-4 模块内存分配失败（此后模块保持失败态）。
 * 被拒绝的报文不改变世界与输入；
 * 接触批整批提交，过期表面、重复或未知触点的事件按触控合同丢弃。
 */
uint32_t gg_game_touch_bridge(void);
int32_t gg_game_touch_frame(const void* utf8, uint32_t bytes);
int32_t gg_game_touch_pointers(const void* utf8, uint32_t bytes);
int32_t gg_game_touch_cancel(const void* utf8, uint32_t bytes);
#ifdef __cplusplus
}
#endif
