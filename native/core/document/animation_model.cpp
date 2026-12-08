// 作者模型只验证冻结轨道及最终候选；不依赖运行时动画实现。
#include "core/document/animation_model.hpp"
#include "core/document/animation_registry.hpp"
#include <cmath>
#include <set>

namespace gg::animation_model {
namespace {
const Json& validation_schema() {
    static const Json result = [] {
        require(available(), "UNSUPPORTED_SCHEMA");
        auto schema = animation_registry::author_schema();
        // 仅在验证副本中处理家族标识，冻结文件与 trackValue 引用不变。
        require(schema.at("$defs").at("clip").at("x-family") == "ANIM", "UNSUPPORTED_SCHEMA");
        schema["$defs"]["clip"].erase("x-family");
        return schema;
    }();
    return result;
}

std::string tint_component(const std::string& path) {
    constexpr std::string_view prefix = "/components/";
    constexpr std::string_view suffix = "/data/tint";
    if (!path.starts_with(prefix) || !path.ends_with(suffix)) return {};
    const auto id = path.substr(prefix.size(), path.size() - prefix.size() - suffix.size());
    return uuid(id) ? id : std::string{};
}

const Json& target_entity(const State& state, const Json& target) {
    const auto scene_id = text(target.at("scopeDocumentId"));
    const auto entity_id = text(target.at("id"));
    const auto scene = state.documents.find(scene_id);
    require(scene != state.documents.end() && scene->second.kind == "scene" && scene->second.schema == 2,
            "INVALID_REFERENCE");
    const auto& entities = scene->second.body.at("entities");
    require(entities.contains(entity_id), "INVALID_REFERENCE");
    return entities.at(entity_id);
}
}

bool supports(const Document& document) {
    return document.kind == "animation.clip" && document.schema == 1 && document.body.is_object();
}

bool has_tint_track(const Document& document) {
    if (!supports(document)) return false;
    const auto tracks = document.body.find("tracks");
    if (tracks == document.body.end() || !tracks->is_array()) return false;
    for (const auto& track : *tracks) {
        const auto path = track.find("path");
        if (path != track.end() && path->is_string() && !tint_component(text(*path)).empty()) return true;
    }
    return false;
}

bool available() { return animation_registry::bound_registry_hash().has_value(); }

const std::string& registry_hash() {
    const auto& result = animation_registry::bound_registry_hash();
    require(result.has_value(), "UNSUPPORTED_SCHEMA");
    return *result;
}

std::vector<Reference> references(const Document& document) {
    std::vector<Reference> result;
    if (!supports(document)) return result;
    const auto& tracks = document.body.at("tracks");
    for (std::size_t i = 0; i < tracks.size(); ++i) {
        const auto& track = tracks.at(i);
        const auto& target = track.at("target");
        const auto scope = text(target.at("scopeDocumentId"));
        const auto prefix = "/tracks/" + std::to_string(i);
        result.push_back({prefix + "/target", "entity", text(target.at("id")), "entity", scope});
        const auto component = tint_component(text(track.at("path")));
        if (!component.empty()) result.push_back({prefix + "/path", "subobject", component, "sprite2d", scope});
    }
    return result;
}

std::vector<ObjectIdentity> identities(const Document&) { return {}; }

void validate(const Document& document, ModelRegistry registry) {
    require(includes_animation(registry) && available() && supports(document), "UNSUPPORTED_SCHEMA");
    require(uuid(document.id) && document.body.dump().size() <= 1048576, "UNSUPPORTED_SCHEMA");
    schema_check_definition(Json{{"kind", document.kind}, {"schemaVersion", document.schema}, {"body", document.body}},
                            validation_schema(), "/$defs/clip");
    const auto& body = document.body;
    const auto duration = body.at("durationTicks").get<std::uint64_t>();
    require(duration != 0 || !body.at("loop").get<bool>(), "TYPE_MISMATCH");
    std::set<std::string> channels;
    std::string scene_id, entity_id;
    for (const auto& track : body.at("tracks")) {
        const auto& target = track.at("target");
        if (scene_id.empty()) {
            scene_id = text(target.at("scopeDocumentId"));
            entity_id = text(target.at("id"));
        }
        require(scene_id == text(target.at("scopeDocumentId")) && entity_id == text(target.at("id")),
                "INVALID_REFERENCE");
        const auto path = text(track.at("path"));
        require(channels.insert(path).second, "ANIMATION_TRACK_DUPLICATE");
        const bool tint = !tint_component(path).empty();
        require(text(track.at("valueType")) == (tint ? "rgba" : "f64"), "ANIMATION_TRACK_TYPE");
        const double limit = path == "/transform/rotation" ? 360000.0 :
            (path == "/transform/scaleX" || path == "/transform/scaleY" ? 10000.0 : 1000000000.0);
        std::uint64_t previous = 0;
        bool first = true;
        for (const auto& key : track.at("keys")) {
            const auto tick = key.at("tick").get<std::uint64_t>();
            require(tick <= duration && (first || tick > previous), "TYPE_MISMATCH");
            previous = tick;
            first = false;
            const auto& value = key.at("value");
            require(value.at("type") == track.at("valueType"), "ANIMATION_TRACK_TYPE");
            if (!tint) {
                const double scalar = value.at("value").get<double>();
                require(std::isfinite(scalar) && std::abs(scalar) <= limit, "TYPE_MISMATCH");
                if (path == "/transform/scaleX" || path == "/transform/scaleY")
                    require(std::abs(scalar) >= 0.000001, "TYPE_MISMATCH");
            }
        }
    }
}

void validate_state(const State& state, ModelRegistry registry) {
    // 逐剪辑核对被引用实体与组件的归属，即使播放器尚未挂载也不绕过引用检查。
    for (const auto& [id, document] : state.documents) {
        if (!supports(document)) continue;
        for (const auto& track : document.body.at("tracks")) {
            const auto& entity = target_entity(state, track.at("target"));
            const auto path = text(track.at("path"));
            const auto component = tint_component(path);
            if (!component.empty()) {
                const auto& components = entity.at("components");
                require(components.contains(component), "INVALID_REFERENCE");
                const auto& sprite = components.at(component);
                const int version = registry == ModelRegistry::animation_2 ? 1 : 2;
                require(sprite.at("type") == "sprite2d" && sprite.at("schemaVersion") == version &&
                        sprite.at("enabled") == true, "INVALID_REFERENCE");
            }
            if (path == "/transform/scaleX" || path == "/transform/scaleY") {
                const auto axis = path == "/transform/scaleX" ? "scaleX" : "scaleY";
                const double initial = entity.at("transform").at(axis).get<double>();
                require(std::isfinite(initial) && std::abs(initial) >= 0.000001, "TYPE_MISMATCH");
                for (const auto& key : track.at("keys")) {
                    const double value = key.at("value").at("value").get<double>();
                    require(std::signbit(value) == std::signbit(initial), "TYPE_MISMATCH");
                }
            }
        }
    }
    // 已停用播放器仍保留引用和所属场景约束，只有启用计数可忽略它。
    for (const auto& [scene_id, scene] : state.documents) {
        if (scene.kind != "scene" || scene.schema != 2) continue;
        for (const auto& [entity_id, entity] : scene.body.at("entities").items()) {
            unsigned enabled = 0;
            for (const auto& component : entity.at("components")) {
                if (component.at("type") != "animation.player") continue;
                if (component.at("enabled").get<bool>()) ++enabled;
                const auto clip_id = text(component.at("data").at("clip").at("id"));
                const auto clip = state.documents.find(clip_id);
                require(clip != state.documents.end() && supports(clip->second), "INVALID_REFERENCE");
                for (const auto& track : clip->second.body.at("tracks")) {
                    const auto& target = track.at("target");
                    require(target.at("id") == entity_id && target.at("scopeDocumentId") == scene_id,
                            "INVALID_REFERENCE");
                }
            }
            require(enabled <= 1, "INVALID_REFERENCE");
        }
    }
}

void canonicalize(Document&) {
    // 对象键序由现有规范 JSON 负责；轨道与关键帧数组不重排。
}

std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove) {
    require(supports(document) && !remove, "INVALID_PATH");
    require(path == "/durationTicks" || path == "/loop" || path == "/tracks" || path == "/events",
            "INVALID_PATH");
    return {path.substr(1)};
}

Json describe() {
    return {{"kind", "animation.clip"}, {"schemaVersion", 1}, {"namespace", "document"},
            {"status", "implemented"}, {"semanticRuleIds", {"gg-animation-authoring-rules/1"}}};
}

void validate_player_component(const Json& component, const std::string&) {
    require(available(), "UNSUPPORTED_SCHEMA");
    schema_check_definition(component, validation_schema(), "/$defs/player");
}
} // namespace gg::animation_model
