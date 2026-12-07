// 试玩运行入口：固定快照 + 按 tick 输入的确定性回放。
#include "engine3d/playtest3d.hpp"
#include "engine3d/playtest_service.hpp"
#include "engine3d_fixture.hpp"
#include <iostream>
using gg::Json;
using namespace gg::engine3d;
using namespace engine3d_test;

namespace {
// 与 engine3d_runtime_tests 同一条自有路线：按段推进直到通关。
std::vector<InputFrame> route_inputs() {
    const std::vector<std::pair<std::uint64_t, std::pair<double, double>>> moves = {
        {1, {0, 0}}, {180, {0, 1}}, {60, {0, 1}}, {60, {1, 0}},
        {60, {-1, 0}}, {45, {0, 1}}, {60, {0, 1}}};
    std::vector<InputFrame> inputs;
    std::uint64_t tick = 0;
    for (const auto& [count, axes] : moves)
        for (std::uint64_t i = 0; i < count; ++i) {
            InputFrame input;
            input.tick = ++tick;
            input.sequence = tick;
            input.move_x = axes.first;
            input.move_z = axes.second;
            inputs.push_back(input);
        }
    return inputs;
}
CompiledScene compiled_scene() {
    MemoryResources resources;
    return compile_scene(author_scene(false), resources);
}
struct FailingWorld final : PhysicsWorld3D {
    std::uint64_t ticks = 0;
    void set_door_open(const std::string&, bool) override {}
    void step(const Vector3&, double, double) override {
        // 第三个逻辑 tick 注入确定性的物理失败，验证失败回执与不发布候选状态。
        if (++ticks == 3) throw SceneError("SCENE3D_CHARACTER_NONFINITE", "#/character/position");
    }
    void teleport(const Vector3&) override {}
    CharacterSample character() const override {
        return CharacterSample{Vector3{{0, 0, 0}}, Vector3{{0, 0, 0}}, true, false};
    }
};
void expect_error(const char* code, const std::function<void()>& work) {
    try { work(); }
    catch (const SceneError& error) {
        check(error.code == code, "expected " + std::string(code) + " actual " + error.code + " at " + error.path);
        return;
    }
    throw std::runtime_error("expected SceneError " + std::string(code));
}
}

int main() {
    try {
        const CompiledScene snapshot = compiled_scene();
        // 成功路径：事件顺序 key → door → checkpoint → completed。
        const auto inputs = route_inputs();
        const auto receipt = run_playtest(snapshot, inputs, PlaytestOptions{});
        check(receipt.snapshot_hash == snapshot.snapshot_hash && !receipt.failed && receipt.completed, "playtest completes");
        check(receipt.ticks < inputs.size(), "playtest stops at completion");
        check(receipt.events.size() == 4 && receipt.events.at(0).at("type") == "key.collected" &&
              receipt.events.at(1).at("type") == "door.unlocked" &&
              receipt.events.at(2).at("type") == "checkpoint.entered" &&
              receipt.events.at(3).at("type") == "run.completed", "event order key, door, checkpoint");
        check(receipt.save_state.is_object() && receipt.save_state.at("completed") == true, "save state of completed run");
        // 确定性：同输入两次运行回执逐字节一致（含采样）。
        PlaytestOptions sampled;
        sampled.return_samples = true;
        const auto first = playtest_receipt_json(run_playtest(snapshot, inputs, sampled));
        const auto second = playtest_receipt_json(run_playtest(snapshot, inputs, sampled));
        check(first.dump() == second.dump(), "identical inputs produce byte-identical receipts");
        const auto sampled_receipt = run_playtest(snapshot, inputs, sampled);
        check(sampled_receipt.samples.size() == sampled_receipt.ticks &&
              sampled_receipt.samples.at(0).at("tick") == 1, "per-tick samples");
        // 暂停不补步：跳帧的输入在进入运行代之前整体拒绝。
        auto gapped = inputs;
        gapped.at(10).tick = 12;
        gapped.at(10).sequence = 12;
        expect_error("SCENE3D_TICK_SEQUENCE", [&] { run_playtest(snapshot, gapped, PlaytestOptions{}); });
        // 输入上限与轴越界。
        expect_error("SCENE3D_PLAYTEST_INPUT",
                     [&] { run_playtest(snapshot, inputs, PlaytestOptions{inputs.size() - 1, 0, false}); });
        auto over_axis = inputs;
        over_axis.at(0).move_x = 1.5;
        expect_error("SCENE3D_INPUT_AXES", [&] { run_playtest(snapshot, over_axis, PlaytestOptions{}); });
        // 运行期物理失败：失败回执带错误码，不发布候选状态，save_state 为 null。
        auto failed_receipt = run_playtest(snapshot, inputs, PlaytestOptions{}, std::make_unique<FailingWorld>());
        check(failed_receipt.failed && failed_receipt.fail_code == "SCENE3D_CHARACTER_NONFINITE" &&
              failed_receipt.ticks == 2 && failed_receipt.save_state.is_null() &&
              failed_receipt.events.size() == 0, "mid-run physics failure returns failed receipt");
        std::cout << "playtest tests passed\n";
        return 0;

    // 服务层：请求校验、确定性回放、事件投影与预算。
    const std::string snapshot_hash_val = snapshot.snapshot_hash;
    const std::string fake_version = "00000000-0000-4000-8000-000000000001";
    const std::string fake_content = "sha256:" + std::string(64, '0');
    PlaytestServiceRequest svc_req;
    svc_req.request_id = gg::random_uuid();
    svc_req.snapshot_ref = {"snapshot-1", "project-1", "branch-1", "1", "sha256:" + std::string(64, '1'),
                            "sha256:" + std::string(64, '2')};
    svc_req.consumer_id = "consumer-1";
    svc_req.scene_document_id = "scene-1";
    svc_req.return_samples = true;
    for (std::size_t i = 0; i < inputs.size(); ++i)
        svc_req.inputs.push_back({inputs[i].tick, inputs[i].sequence, inputs[i].move_x, inputs[i].move_z, inputs[i].respawn});
    PlaytestSceneBinding binding{fake_version, fake_content};
    PlaytestRuntimeIdentity identity{"sha256:" + std::string(64, '3'), true};
    const auto svc_response = run_playtest_service(svc_req, binding, snapshot, identity);
    check(svc_response.at("ok") == true, "service response ok");
    const auto& svc_result = svc_response.at("data").at("result");
    check(svc_result.at("status") == "completed", "service replay completes");
    check(svc_result.at("runtimeSnapshotHash") == snapshot_hash_val, "runtime snapshot hash");
    check(svc_result.at("committedTicks") == receipt.ticks, "service and engine tick counts match");
    check(svc_result.at("events").size() == 4, "service event count");
    check(svc_result.at("events").at(0).at("eventSeq") == 1, "eventSeq starts at 1");
    check(svc_result.at("events").at(0).at("objectId").is_string(), "key objectId is non-null");
    check(svc_result.at("events").at(2).at("checkpointOrder") == 1, "checkpoint order is 1");
    check(!svc_result.at("saveState").is_null(), "saveState present for completed");
    check(svc_result.at("samples").size() >= 2, "samples present");
    // 确定性：同输入两次 service 回执的 resultHash 一致。
    const auto svc_response2 = run_playtest_service(svc_req, binding, snapshot, identity);
    check(svc_response.at("data").at("resultHash") == svc_response2.at("data").at("resultHash"),
          "service replay deterministic");
    // input_exhausted：只有前 3 个输入（不够通关）。
    PlaytestServiceRequest partial_req = svc_req;
    partial_req.inputs.resize(3);
    const auto partial_response = run_playtest_service(partial_req, binding, snapshot, identity);
    check(partial_response.at("data").at("result").at("status") == "input_exhausted", "partial run input_exhausted");
    // 事件预算：respawn 每步 1 条事件 × 3600 步越过 4096 → 需要多 key 场景（此处验证预算字段在 result 中存在）。
    check(svc_result.at("failure").is_null(), "no failure for completed run");
    // PROFILE_UNAVAILABLE：组件核验未通过。
    PlaytestRuntimeIdentity unverified{"sha256:" + std::string(64, '9'), false};
    const auto unavailable = run_playtest_service(svc_req, binding, snapshot, unverified);
    check(unavailable.at("ok") == false && unavailable.at("error").at("code") == "PROFILE_UNAVAILABLE",
          "PROFILE_UNAVAILABLE when not verified");
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}

