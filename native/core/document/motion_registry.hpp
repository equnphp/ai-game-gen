// 静态运动作者文档的独立版本。父目录发现身份和旧快照选表逻辑保留。
#pragma once
#include "core/document/document.hpp"
namespace gg::motion_registry {
const std::optional<std::string>& bound_hash();
const Json& schema();
const Json& registration();
Json describe();
void validate_links(const State& state);
}
