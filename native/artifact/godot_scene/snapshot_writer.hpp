// 连接已保留的 Core 快照与静态 Godot 场景写出器。
#pragma once

#include "artifact/godot_scene/scene_writer.hpp"

namespace gg {
class SnapshotReadPort;
}

namespace gg::artifact::godot {
// 调用方维持已校验快照的读事务和项目租约，直到返回全部场景文件。
SceneProject emit_snapshot_scene(SnapshotReadPort& snapshot, const std::string& export_document_id,
                                 const std::function<void()>& checkpoint = {});

// 本机开发入口。项目目录必须由调用者授权，capture 必须是 Core 的实际保留回执。
// 仅借用已存在的 consumer，释放仍归保存协调器或创建该 consumer 的调用者。
SceneProject read_snapshot_scene(const std::string& granted_project_root, const Json& capture,
                                 const std::string& export_document_id);
}
