// 私有协议 gg-scene3d-playtest/1 的服务层：请求校验、确定性回放与回执组装。
// 裁定：architecture/full-local-v1/packages/scene3d-playtest-replay.1（README 与冻结 Schema）。
#pragma once
#include "engine3d/playtest3d.hpp"
namespace gg::engine3d {
// 服务层错误（ok:false 回执的 error 对象）；path 为空串按 null 投影。
struct PlaytestServiceError {
    std::string code;
    std::string message_key;
    std::string path;
    bool retryable = false;
};
struct PlaytestSnapshotRef {
    std::string snapshot_id, project_id, branch_id;
    std::string head_revision, manifest_hash, schema_catalog_hash;
};
struct PlaytestServiceInput {
    std::uint64_t tick = 0, sequence = 0;
    double move_x = 0, move_z = 0;
    bool respawn = false;
};
struct PlaytestServiceRequest {
    std::string request_id;
    PlaytestSnapshotRef snapshot_ref;
    std::string consumer_id, scene_document_id;
    std::vector<PlaytestServiceInput> inputs;
    bool return_samples = false;
};
struct PlaytestSceneBinding {
    std::string version_id;      // sceneVersionId
    std::string content_hash;    // sceneContentHash
};
struct PlaytestRuntimeIdentity {
    std::string runtime_build_hash;   // sha256:…，绑定实际运行组件构建
    bool profile_verified = false;    // 运行组件核验未完成时返回 PROFILE_UNAVAILABLE
};
// 请求整体校验：512 KiB、冻结 Schema、序号连续与轴幅值（先检查全序列再建 Runtime）。
// 失败返回服务错误；成功时 out 填充投影。
PlaytestServiceError parse_playtest_request(const std::string& raw, PlaytestServiceRequest& out);
// 规范 inputs 数组（gg-json-v1 紧凑、稳定键序、数组保序）的 SHA-256。
std::string playtest_input_trace_hash(const PlaytestServiceRequest& request);
// 运行并组装 ok:true/false 的完整回执 envelope。失败边界（含 PLAYTEST_EVENT_LIMIT）
// 按裁定：丢整步证据、committedTicks 为上一步、saveState=null。
Json run_playtest_service(const PlaytestServiceRequest& request, const PlaytestSceneBinding& scene,
                          const CompiledScene& compiled, const PlaytestRuntimeIdentity& identity,
                          std::unique_ptr<PhysicsWorld3D> injected_world = {});
}
