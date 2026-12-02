// 使用共享编译器校验固定 Graph1，再将受支持的行为写为可编辑脚本。
#pragma once

#include "artifact/godot_scene/scene_writer.hpp"

namespace gg::artifact::godot {
struct GraphScript {
    std::string source;
    Json source_map;
};

GraphScript emit_graph_script(const Document& graph, const Document* input_map, unsigned fixed_step_hz,
                              const std::string& script_path, const std::string& target_node_path);
}
