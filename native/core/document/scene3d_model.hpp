// scene3d作者注册只连接结构、身份和规范预像；运行时与Jolt不进入Core。
#pragma once
#include "core/document/model_v2.hpp"

namespace gg::scene3d_model {
bool supports(const Document& document);
bool available();
const std::optional<std::string>& bound_registry_hash();
std::string schema_hash();
Json empty_scene(const std::string& name);
Json describe();
void canonicalize(Document& document);
void validate(const Document& document);
std::vector<ObjectIdentity> identities(const Document& document);
std::vector<Reference> references(const Document& document);
std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove);
}
