// Godot 静态场景写出只消费 Artifact 已冻结的作者状态，交由上层提交产物。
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

// 第一阶段只处理静态 Scene 2 的节点和项目设置。调用方先核对完整 SEM 闭包和发布条件。
SceneProject emit_scene_project(const State& frozen, const std::string& export_document_id,
                                const std::function<void()>& checkpoint = {});
}
