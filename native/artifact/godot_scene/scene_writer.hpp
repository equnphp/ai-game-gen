// Godot 工程写出只消费已冻结的作者状态，交由上层提交产物。
#pragma once

#include "core/document/document.hpp"

namespace gg::artifact::godot {
inline constexpr std::string_view profile_id = "godot-4.5";
inline constexpr std::string_view exact_version = "4.5.1-stable";

struct Rejection : gg::Error {
    std::string document_id;
    std::string source_path;

    Rejection(const char* code, std::string document_id, std::string source_path);
};

struct SceneProject {
    // 路径为项目内 UTF-8 相对路径。组件不接收输出路径，也不直接触碰磁盘。
    std::map<std::string, std::string> files;
    Json source_map;
};

// 写出受支持的 Scene 2 与 Graph1。调用方负责完整 SEM 门禁与最终产物提交。
SceneProject emit_scene_project(const State& frozen, const std::string& export_document_id,
                                const std::function<void()>& checkpoint = {});
}
