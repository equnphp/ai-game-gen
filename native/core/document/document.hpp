// 候选状态在内存中整体校验；一个批次允许先删除引用再删除目标。
#pragma once
#include "core/schema/value.hpp"
#include <map>
#include <optional>
#include <set>
#include <string_view>
namespace gg {
struct Document {
    std::string id, version, kind, content_hash;
    int schema = 1;
    Json body;
};
struct AssetVersion {
    std::string version, content_hash, media_type;
    Json metadata, source, license;
    std::uint64_t bytes = 0;
    std::string metadata_hash;
};
struct State {
    std::map<std::string, Document> documents;
    std::set<std::string> assets;
    int format = 1;
    // 新格式的类型取自冻结资产版本，不能根据当前文件名推断引用兼容性。
    std::map<std::string, std::string> asset_types;
    std::map<std::string, AssetVersion> asset_versions;
};
struct Reference {
    std::string path, kind, target;
    std::string expected_type, scope_document;
    bool required = true;
};
std::vector<Reference> references(const Document& document);
bool known_document(const Document& document);
enum class ModelRegistry { legacy, graph2, text_map, project_export, public_offline, scene3d, animation_1, animation_2, fps_rules, fps_rules_v2, motion, fps_rules_v3, fps_rules_v4, fps_rules_v5 };
// 同一快照只能使用一代规则。旧版登记身份不可被新玩法覆盖。
inline bool is_fps_registry(ModelRegistry registry) {
    return registry==ModelRegistry::fps_rules || registry==ModelRegistry::fps_rules_v2 || registry==ModelRegistry::fps_rules_v3 || registry==ModelRegistry::fps_rules_v4 || registry==ModelRegistry::fps_rules_v5;
}
inline ModelRegistry fps_registry(int version) {
    if(version==5)return ModelRegistry::fps_rules_v5;
    if(version==4)return ModelRegistry::fps_rules_v4;
    if(version==3)return ModelRegistry::fps_rules_v3;
    if(version==2)return ModelRegistry::fps_rules_v2;
    require(version==1,"UNSUPPORTED_SCHEMA");
    return ModelRegistry::fps_rules;
}
// 运动子表继承多精灵和染色能力。原动画快照仍按登记代次读取。
inline bool includes_tint(ModelRegistry registry) {
    return registry == ModelRegistry::animation_2 || registry == ModelRegistry::motion;
}
// 旧动画导出器只接受已实际实现的两个快照档，不可随作者表的继承自动扩档。
inline bool animation_export_registry(ModelRegistry registry) {
    return registry == ModelRegistry::animation_1 || registry == ModelRegistry::animation_2;
}
inline bool includes_animation(ModelRegistry registry) {
    return registry == ModelRegistry::animation_1 || includes_tint(registry);
}
inline bool includes_maps(ModelRegistry registry) {
    return registry == ModelRegistry::text_map || registry == ModelRegistry::project_export || registry == ModelRegistry::public_offline || registry == ModelRegistry::scene3d || is_fps_registry(registry) || includes_animation(registry);
}
inline bool export_config(const Document& doc) { return doc.kind=="project.export" && doc.schema==2; }
ModelRegistry active_author_registry();
std::optional<ModelRegistry> registry_from_hash(std::string_view digest);
void validate_document(const Document& document,ModelRegistry registry);
inline void validate_document(const Document& document) {
    validate_document(document,document.kind=="motion.space"?ModelRegistry::motion:
                       document.kind=="scene3d.fps_rules"?fps_registry(document.schema):
                       document.kind=="scene3d"?ModelRegistry::scene3d:active_author_registry());
}
void validate_state(const State& state, const std::string& settings_id,ModelRegistry registry);
void apply_operations(State& state, const Json& operations);
Json delta(const State& before, const State& after);
ModelRegistry minimum_registry(const State& state, ModelRegistry generation=ModelRegistry::public_offline);
inline void validate_state(const State& state,const std::string& settings_id) {
    validate_state(state,settings_id,minimum_registry(state));
}
const std::string& registry_hash(ModelRegistry registry);
// schema_catalog_hash 非空时按原登记摘要重建（历史行），写入路径留空取 registry_hash。
Json manifest(const State& state, const std::string& project, const std::string& branch,
              std::int64_t revision,ModelRegistry registry,const std::string& schema_catalog_hash = {});
}
