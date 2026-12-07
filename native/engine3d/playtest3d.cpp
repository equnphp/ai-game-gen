#include "engine3d/playtest3d.hpp"
#include <cmath>
namespace gg::engine3d {
namespace {
[[noreturn]] void reject(const char* code, const std::string& path) { throw SceneError(code, path); }
Json event_json(const DomainEvent& event) {
    // 回执事件固定五字段；keyId/order 为默认值时也保留，保证同输入字节稳定。
    return {{"tick", event.tick}, {"type", event.type}, {"objectId", event.object_id},
            {"keyId", event.key_id}, {"order", event.order}};
}
Json sample_json(std::uint64_t tick, const Vector3& position, const Quaternion& rotation, bool grounded) {
    return {{"tick", tick}, {"grounded", grounded},
            {"position", Json::array({position[0], position[1], position[2]})},
            {"rotation", Json::array({rotation.value[0], rotation.value[1], rotation.value[2], rotation.value[3]})}};
}
void validate_inputs(const std::vector<InputFrame>& inputs, const PlaytestOptions& options) {
    // 输入脚本在进入运行代之前整体校验：调用方错误不污染运行状态，也不产生部分候选。
    if (inputs.size() > options.max_ticks) reject("SCENE3D_PLAYTEST_INPUT", "#/inputs");
    if (options.return_samples && options.max_samples == 0) reject("SCENE3D_PLAYTEST_INPUT", "#/options/maxSamples");
    for (std::size_t index = 0; index < inputs.size(); ++index) {
        const auto path = "#/inputs/" + std::to_string(index);
        const auto& input = inputs[index];
        // 暂停不补步：每个输入必须是上一逻辑帧的后继，跳过的 tick 不模拟。
        if (input.tick != index + 1 || input.sequence != index + 1) reject("SCENE3D_TICK_SEQUENCE", path);
        if (!std::isfinite(input.move_x) || !std::isfinite(input.move_z) ||
            std::abs(input.move_x) > 1 || std::abs(input.move_z) > 1 ||
            std::hypot(input.move_x, input.move_z) > 1.0000001)
            reject("SCENE3D_INPUT_AXES", path);
    }
}
}
Json playtest_receipt_json(const PlaytestReceipt& receipt) {
    return {{"snapshotHash", receipt.snapshot_hash}, {"ticks", receipt.ticks},
            {"completed", receipt.completed}, {"failed", receipt.failed},
            {"failCode", receipt.fail_code}, {"events", receipt.events},
            {"saveState", receipt.save_state}, {"samples", receipt.samples}};
}
PlaytestReceipt run_playtest(const CompiledScene& scene, const std::vector<InputFrame>& inputs,
                             const PlaytestOptions& options,
                             std::unique_ptr<PhysicsWorld3D> injected_world) {
    validate_inputs(inputs, options);
    PlaytestReceipt receipt;
    receipt.snapshot_hash = scene.snapshot_hash;
    Runtime runtime(scene, std::nullopt, std::move(injected_world));
    for (const auto& input : inputs) {
        try {
            const auto& emitted = runtime.step(input);
            for (const auto& event : emitted) receipt.events.push_back(event_json(event));
            ++receipt.ticks;
            if (options.return_samples && receipt.samples.size() < options.max_samples) {
                const auto& frame = runtime.current_frame();
                receipt.samples.push_back(sample_json(input.tick, frame.character_position,
                                                      frame.character_rotation, frame.grounded));
            }
            if (runtime.completed()) {
                receipt.completed = true;
                break;
            }
        } catch (const gg::Error& error) {
            // 运行代失败：保留已提交事件，不发布失败 tick 的候选状态，也不提供 save_state。
            receipt.failed = true;
            receipt.fail_code = error.code;
            receipt.save_state = nullptr;
            return receipt;
        }
    }
    receipt.save_state = runtime.save_state();
    return receipt;
}
}
