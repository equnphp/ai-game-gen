// 动画作者模型只处理文档语义；持久化、引用索引和事务提交由 Core 负责。
#pragma once
#include "core/document/model_v2.hpp"

namespace gg::animation_model {
bool supports(const Document& document);
bool has_tint_track(const Document& document);
bool available();
const std::string& registry_hash();
std::vector<Reference> references(const Document& document);
std::vector<ObjectIdentity> identities(const Document& document);
void validate(const Document& document, ModelRegistry registry = ModelRegistry::animation_1);
void validate_state(const State& state, ModelRegistry registry);
void canonicalize(Document& document);
std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove);
Json describe();
void validate_player_component(const Json& component, const std::string& path);
}
