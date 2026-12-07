// scene3d作者注册只连接结构、身份和规范预像；运行时与Jolt不进入Core。
#pragma once
#include "core/document/model_v2.hpp"

namespace gg::scene3d_model {
bool supports(const Document& document);
bool available();
const std::optional<std::string>& bound_registry_hash();
// 历史注册行（9bc 严格、a9 过渡）与现行注册的识别；行元数据仅用于诊断与汇报，写路径恒用现行注册。
struct RegistryRow {
    std::string schema_catalog_hash;
    std::string resource_validation;
    bool may_generate_new_revision = false;
};
bool known_registry_hash(const std::string& schema_catalog_hash);
std::vector<RegistryRow> history_registry_rows();
std::string schema_hash();
Json empty_scene(const std::string& name);
Json describe();
std::optional<std::string> field_unit(const Document& document, const std::string& path);
// 只做与工程状态无关的对象 Schema 校验；失败统一为 SCENE3D_SCHEMA。
void validate_object(const Json& object);
void canonicalize(Document& document);
void validate(const Document& document);
std::vector<ObjectIdentity> identities(const Document& document);
std::vector<Reference> references(const Document& document);
std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove);
}
