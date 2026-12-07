// 试玩运行入口：固定快照 + 按 tick 输入的确定性回放；失败不发布部分候选状态。
#pragma once
#include "engine3d/runtime3d.hpp"
namespace gg::engine3d {
struct PlaytestOptions {
    // 60 秒逻辑帧上限；return_samples 时每 tick 追加一份角色采样，超过 max_samples 停止追加。
    std::uint64_t max_ticks = 3600;
    std::size_t max_samples = 600;
    bool return_samples = false;
};
struct PlaytestReceipt {
    std::string snapshot_hash;
    std::uint64_t ticks = 0;          // 实际提交的逻辑帧数
    bool completed = false;
    bool failed = false;
    std::string fail_code;            // failed 时为 SCENE3D_* 错误码
    Json events = Json::array();      // 已提交的领域事件（按 tick 顺序）
    Json save_state;                  // failed 时为 null
    Json samples = Json::array();
};
// 规范 JSON（键序由序列化器决定），同输入两次运行的 dump() 逐字节一致。
Json playtest_receipt_json(const PlaytestReceipt& receipt);
// injected_world 仅供测试注入探针世界；生产路径留空使用 Jolt。
PlaytestReceipt run_playtest(const CompiledScene& scene, const std::vector<InputFrame>& inputs,
                             const PlaytestOptions& options,
                             std::unique_ptr<PhysicsWorld3D> injected_world = {});
}
