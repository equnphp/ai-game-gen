// 固定源文档先校验原字节与归属，再按运行时轨道计划降低；没有 head 回退。
#include "artifact/animation/sprite_sources.hpp"
#include "core/document/animation_registry.hpp"
#include "engine/animation.hpp"
#include "engine/catalog.hpp"
#include "contracts.hpp"
#include <numbers>

namespace gg::artifact::sprite_animation {
namespace {
const Document& document(SnapshotReadPort& source, const std::string& id, std::string_view kind, int schema) {
    const auto& documents = source.state().documents;
    const auto row = documents.find(id);
    require(row != documents.end(), "SNAPSHOT_REFERENCE_MISSING");
    const auto& doc = row->second;
    require(doc.id == id && doc.kind == kind && doc.schema == schema && uuid(doc.version), "UNSUPPORTED_SCHEMA");
    // 读口按固定 manifest 行回读正文并检查内容摘要；这里使用同一视图中已解析的模型。
    (void)source.document_bytes(id);
    return doc;
}

std::pair<std::string, std::string> channel_for(const std::string& path, const Json& entity, bool tint) {
    static const auto tracks = parse(animation_tracks_json).at("tracks");
    for (const auto& row : tracks) {
        if (row.at("authorPath") == path && row.at("componentType").is_null()) return {text(row.at("id")), {}};
    }
    constexpr std::string_view prefix = "/components/", suffix = "/data/tint";
    require(path.starts_with(prefix) && path.ends_with(suffix), "ANIMATION_TRACK_UNREGISTERED");
    require(tint, "CAPABILITY_NOT_IMPLEMENTED");
    // 作者、降低结果与渲染 draw 共用同一组件 UUID，不能以实体下第一个精灵代替。
    auto id = path.substr(prefix.size(), path.size() - prefix.size() - suffix.size());
    const auto& components = entity.at("components");
    require(uuid(id) && components.contains(id), "ANIMATION_TRACK_TARGET");
    const auto& sprite = components.at(id);
    require(sprite.at("type") == "sprite2d" && sprite.at("schemaVersion") == 1 &&
            sprite.at("enabled") == true, "ANIMATION_TRACK_TARGET");
    return {"sprite.tint", std::move(id)};
}

Json lower_tracks(const Document& clip, const std::string& scene, const std::string& owner,
                  const Json& entity, bool tint, std::size_t& track_count, std::size_t& key_count,
                  const std::function<void()>& checkpoint) {
    std::map<std::pair<std::string, std::string>, Json> channels;
    for (const auto& track : clip.body.at("tracks")) {
        checkpoint();
        const auto& target = track.at("target");
        require(target.at("scopeDocumentId") == scene && target.at("id") == owner, "ANIMATION_TRACK_TARGET");
        auto [field, component] = channel_for(text(track.at("path")), entity, tint);
        const auto& values = track.at("keys");
        require(++track_count <= 1024 && values.size() <= 65536 - key_count, "ANIMATION_PLAN_LIMIT");
        key_count += values.size();
        Json keys = Json::array();
        for (const auto& key : values) {
            auto scalar = key.at("value").at("value");
            // 作者以度存储，运行时以弧度消费；顺序与 easing 直接继承已校验的关键帧。
            if (field == "local.rotation") scalar = scalar.get<double>() * (std::numbers::pi / 180.0);
            keys.push_back({{"tick", key.at("tick")}, {"easing", key.at("easing")}, {"value", std::move(scalar)}});
        }
        Json row = {{"fieldId", field}, {"targetEntityId", owner},
            {"targetComponentId", component.empty() ? Json(nullptr) : Json(component)},
            {"valueType", track.at("valueType")}, {"keys", std::move(keys)}};
        require(channels.emplace(std::pair{std::move(field), std::move(component)}, std::move(row)).second,
                "ANIMATION_TRACK_DUPLICATE");
    }
    Json result = Json::array();
    for (auto& [_, track] : channels) result.push_back(std::move(track));
    return result;
}
}

RetainedSources read_retained_sources(SnapshotReadPort& source, const Json& snapshot_ref,
    const std::string& settings_id, const std::string& scene_id, const AuthorAnimationBinding& binding,
    const std::function<void()>& checkpoint) {
    checkpoint();
    require(source.purpose() == "game_export", "SNAPSHOT_CONSUMER_INVALID");
    require(snapshot_ref.is_object() && snapshot_ref.size() == 6 && snapshot_ref == source.reference(),
            "SNAPSHOT_IDENTITY_MISMATCH");
    const auto registry = registry_from_hash(text(snapshot_ref.at("schemaCatalogHash")));
    require(registry && animation_export_registry(*registry) && snapshot_ref.at("schemaCatalogHash") == binding.animation_registry_hash,
            "SNAPSHOT_CATALOG_UNSUPPORTED");
    require(binding.track_registry_hash == contracts::animation_track_registry_hash(),
            "ANIMATION_TRACK_REGISTRY_MISMATCH");
    // 这里固定编译输入身份，实际运行档是否可安装由外层受控装配核验。
    require(content_hash(binding.profile_hash) && !binding.compiler_build.empty(), "ANIMATION_PROFILE_MISMATCH");
    const auto& settings = document(source, settings_id, "project.settings", 2);
    const auto& scene = document(source, scene_id, "scene", 2);
    require(settings.body.at("entryGraphs").empty(), "CAPABILITY_NOT_IMPLEMENTED");
    std::map<std::string, Json> players, clips;
    std::set<std::string> owners;
    std::size_t track_count = 0, key_count = 0;
    for (const auto& [owner, entity] : scene.body.at("entities").items()) {
        checkpoint();
        for (const auto& [component_id, component] : entity.at("components").items()) {
            if (component.at("enabled") == false) continue;
            const auto type = text(component.at("type"));
            if (type == "graph.behavior") {
                require(component.at("schemaVersion") == 1, "CAPABILITY_NOT_IMPLEMENTED");
                const auto& graph = document(source, text(component.at("data").at("graph").at("id")), "graph", 1);
                for (const auto& node : graph.body.at("nodes"))
                    require(node.at("type") != "audio.play", "CAPABILITY_NOT_IMPLEMENTED");
            }
            if (type != "animation.player") {
                require(type == "camera2d" || type == "sprite2d" || type == "graph.behavior" ||
                        type == "input.controller", "CAPABILITY_NOT_IMPLEMENTED");
                continue;
            }
            require(players.size() < 256, "ANIMATION_PLAN_LIMIT");
            require(owners.insert(owner).second, "ANIMATION_PLAYER_DUPLICATE");
            const auto& data = component.at("data");
            require(data.at("playOnStart") == true, "ANIMATION_PLAYER_PLAY_ON_START_UNSUPPORTED");
            require(data.at("speed") == 1, "ANIMATION_PLAYER_SPEED_UNSUPPORTED");
            require(data.at("layer") == 0, "ANIMATION_PLAYER_LAYER_UNSUPPORTED");
            const auto& clip = document(source, text(data.at("clip").at("id")), "animation.clip", 1);
            require(clip.body.at("events").empty(), "ANIMATION_EVENTS_UNSUPPORTED");
            auto tracks = lower_tracks(clip, scene.id, owner, entity, *registry == ModelRegistry::animation_2,
                                       track_count, key_count, checkpoint);
            Json row = {{"componentId", component_id}, {"ownerEntityId", owner}, {"clipId", clip.id},
                {"clipVersionId", clip.version}, {"clipSourceHash", clip.content_hash},
                {"durationTicks", clip.body.at("durationTicks")}, {"loop", clip.body.at("loop")},
                {"tracks", std::move(tracks)}};
            require(players.emplace(component_id, std::move(row)).second, "ANIMATION_PLAYER_DUPLICATE");
            clips.try_emplace(clip.id, Json{{"clipId", clip.id}, {"clipVersionId", clip.version},
                                           {"clipSourceHash", clip.content_hash}});
        }
    }
    require(!players.empty(), "ANIMATION_PLAN_EMPTY");
    Json plan = {{"format", "gg-sprite-animation-plan/2"}, {"trackRegistryHash", binding.track_registry_hash},
        {"sourceKind", "retained_snapshot"}, {"snapshotRef", snapshot_ref}, {"sceneDocumentId", scene.id},
        {"sceneVersionId", scene.version}, {"sceneContentHash", scene.content_hash}, {"players", Json::array()}};
    for (auto& [_, player] : players) plan["players"].push_back(std::move(player));
    require(plan.dump().size() <= 4194304, "ANIMATION_PLAN_LIMIT");
    runtime::AnimationPlan parsed;
    const auto issues = runtime::parse_animation_plan(plan, parsed);
    if (!issues.empty()) throw Error(issues.front().code);
    Json cache = {{"snapshotRef", snapshot_ref}, {"sceneDocumentId", scene.id}, {"sceneVersionId", scene.version},
        {"sceneContentHash", scene.content_hash}, {"clipRows", Json::array()}, {"trackRegistryHash", binding.track_registry_hash},
        {"compilerBuild", binding.compiler_build}, {"profileId", profile_id}, {"profileHash", binding.profile_hash}};
    for (auto& [_, clip] : clips) cache["clipRows"].push_back(std::move(clip));
    checkpoint();
    return {std::move(plan), std::move(cache)};
}
}
