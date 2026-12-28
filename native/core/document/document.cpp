// 仅白名单字段可以编辑；extensions只保存语义值，永不执行。
#include "core/document/motion_model.hpp"
#include "core/document/motion_registry.hpp"
#include "core/document/document.hpp"
#include "core/document/map_model.hpp"
#include "core/document/model_v2.hpp"
#include "core/document/animation_model.hpp"
#include "core/document/scene3d_model.hpp"
#include "core/document/scene3d_fps.hpp"
#include <algorithm>
#include <cmath>
#include <set>
#include <sstream>
namespace gg {
namespace {
bool keys(const Json& v, std::initializer_list<const char*> required) {
    if (!v.is_object() || v.size() != required.size()) return false;
    for (const char* k : required) if (!v.contains(k)) return false;
    return true;
}
void name(const Json& v) {
    require(v.is_string(), "TYPE_MISMATCH");
    const auto s = text(v);
    std::size_t size = 0;
    for (unsigned char c : s) if ((c & 0xc0) != 0x80) ++size;
    require(size >= 1 && size <= 80, "LIMIT_EXCEEDED");
}
bool known_entity(const Json& e) {
    return keys(e, {"name","parentId","transform","sprite","extensions"}) &&
        keys(e.at("transform"), {"x","y","rotation","scaleX","scaleY"}) &&
        (e.at("sprite").is_null() || keys(e.at("sprite"), {"assetId"}));
}
void validate_document_impl(const Document& d,ModelRegistry registry) {
    if (scene3d_model::supports(d)) {
        require(registry==ModelRegistry::scene3d || registry==ModelRegistry::fps_rules || registry==ModelRegistry::fps_rules_v2 || registry==ModelRegistry::public_offline,"UNSUPPORTED_SCHEMA");
        scene3d_model::validate(d); return;
    }
    if (registered_model(d)) { validate_model(d,registry); return; }
    require(uuid(d.id) && d.schema == 1 && known_document(d), "UNSUPPORTED_SCHEMA");
    require(d.body.dump().size() <= 1048576, "LIMIT_EXCEEDED");
    name(d.body.at("name"));
    require(d.body.at("extensions").is_object(), "TYPE_MISMATCH");
    if (d.kind == "project.settings") {
        require(uuid(text(d.body.at("defaultSceneId"))), "INVALID_REFERENCE");
        return;
    }
    const auto& entities = d.body.at("entities");
    require(entities.is_object() && entities.size() <= 10000, "LIMIT_EXCEEDED");
    for (auto it = entities.begin(); it != entities.end(); ++it) {
        require(uuid(it.key()), "TYPE_MISMATCH");
        const auto& e = it.value();
        require(known_entity(e), "UNSUPPORTED_SCHEMA");
        name(e.at("name")); require(e.at("extensions").is_object(), "TYPE_MISMATCH");
        for (const auto& n : e.at("transform")) require(n.is_number() && std::isfinite(n.get<double>()), "TYPE_MISMATCH");
        require(e.at("transform").at("scaleX") != 0 && e.at("transform").at("scaleY") != 0, "TYPE_MISMATCH");
        std::set<std::string> chain{it.key()};
        auto parent = e.at("parentId");
        while (!parent.is_null()) {
            const auto id = text(parent);
            require(uuid(id) && entities.contains(id) && chain.insert(id).second, "INVALID_REFERENCE");
            const auto& next = entities.at(id);
            require(next.is_object() && next.contains("parentId"), "TYPE_MISMATCH");
            parent = next.at("parentId");
        }
    }
}
std::vector<std::string> field_path(const Document& d, const std::string& p, bool remove) {
    require(!fps_rules::supports(d),"INVALID_PATH");
    if (scene3d_model::supports(d)) return scene3d_model::field_path(d,p,remove);
    if (registered_model(d)) return model_field_path(d, p, remove);
    require(!p.empty() && p[0] == '/' && p.find('~') == std::string::npos, "INVALID_PATH");
    std::vector<std::string> parts;
    std::stringstream stream(p.substr(1)); std::string part;
    while (std::getline(stream, part, '/')) parts.push_back(part);
    require(!p.ends_with('/') && !parts.empty(), "INVALID_PATH");
    if (parts.size() == 1 && parts[0] == "name") return parts;
    if (d.kind == "project.settings") {
        require(parts.size() == 1 && parts[0] == "defaultSceneId", "INVALID_PATH"); return parts;
    }
    require(d.kind == "scene" && parts.size() >= 2 && parts[0] == "entities" && uuid(parts[1]), "INVALID_PATH");
    if (parts.size() == 2) return parts;
    if (parts.size() == 3) {
        require(parts[2] == "name" || parts[2] == "parentId" || parts[2] == "transform" || parts[2] == "sprite",
                "INVALID_PATH"); return parts;
    }
    require(parts.size() == 4 && parts[2] == "transform" &&
        (parts[3] == "x" || parts[3] == "y" || parts[3] == "rotation" || parts[3] == "scaleX" || parts[3] == "scaleY"),
        "INVALID_PATH");
    return parts;
}
}
void validate_document(const Document& d,ModelRegistry registry) { validate_document_impl(d,registry); }
bool known_document(const Document& d) {
    if (scene3d_model::supports(d)) return scene3d_model::available();
    if (registered_model(d)) return true;
    if (d.schema != 1 || !d.body.is_object()) return false;
    if (d.kind == "project.settings") return keys(d.body, {"name","defaultSceneId","extensions"});
    if (d.kind != "scene" || !keys(d.body, {"name","entities","extensions"}) || !d.body.at("entities").is_object()) return false;
    for (const auto& e : d.body.at("entities")) if (!known_entity(e)) return false;
    return true;
}
std::vector<Reference> references(const Document& d) {
    if (scene3d_model::supports(d)) return scene3d_model::references(d);
    if (registered_model(d)) return model_references(d);
    std::vector<Reference> refs;
    if (d.kind == "project.settings") refs.push_back({"/defaultSceneId", "document", text(d.body.at("defaultSceneId"))});
    else if (d.kind == "scene") for (auto it = d.body.at("entities").begin(); it != d.body.at("entities").end(); ++it) {
        const auto& e = it.value(); const auto prefix = "/entities/" + it.key();
        if (!e.at("parentId").is_null()) refs.push_back({prefix + "/parentId", "entity", text(e.at("parentId"))});
        if (!e.at("sprite").is_null()) refs.push_back({prefix + "/sprite/assetId", "asset", text(e.at("sprite").at("assetId"))});
    }
    return refs;
}
void validate_state(const State& s, const std::string& settings_id,ModelRegistry registry) {
    require(s.documents.size() <= 500 && s.documents.contains(settings_id), "LIMIT_EXCEEDED");
    require(s.documents.at(settings_id).kind == "project.settings", "INVALID_REFERENCE");
    std::set<std::string> identities = s.assets;
    std::map<std::string, ObjectIdentity> targets;
    for (const auto& asset : s.assets) targets.emplace(asset,ObjectIdentity{asset,"asset",
        s.asset_types.contains(asset)?s.asset_types.at(asset):"asset",""});
    for (const auto& [id,d] : s.documents) {
        require(!registered_model(d) || s.format == 2, "FORMAT_UPGRADE_REQUIRED");
        require(identities.insert(id).second, "INVALID_REFERENCE"); validate_document(d,registry);
        targets.emplace(id,ObjectIdentity{id,"document",d.kind,""});
        if (d.kind == "project.settings") require(id == settings_id, "INVALID_REFERENCE");
        if (registered_model(d)) {
            for (const auto& object : model_identities(d)) {
                require(uuid(object.id) && identities.insert(object.id).second, "INVALID_REFERENCE");
                targets.emplace(object.id,object);
            }
        } else if (d.kind == "scene") for (auto it = d.body.at("entities").begin(); it != d.body.at("entities").end(); ++it) {
            require(identities.insert(it.key()).second, "INVALID_REFERENCE");
            targets.emplace(it.key(),ObjectIdentity{it.key(),"entity","entity",id});
        }
    }
    for (const auto& [id,d] : s.documents) for (const auto& ref : references(d)) {
        require(uuid(ref.target) && targets.contains(ref.target), "INVALID_REFERENCE");
        const auto& target = targets.at(ref.target);
        require(target.kind == ref.kind, "INVALID_REFERENCE");
        if (!ref.expected_type.empty()) require(target.type == ref.expected_type, "INVALID_REFERENCE");
        else if (ref.kind == "document") require(target.type == "scene" || target.type == "scene3d", "INVALID_REFERENCE");
        const auto scope = ref.scope_document.empty() && ref.kind == "entity" ? id : ref.scope_document;
        if (ref.kind == "entity" || ref.kind == "subobject") require(target.scope == scope, "INVALID_REFERENCE");
        // A 的冻结规则还约束组件内的变量引用，写回旧摘要时必须保留这条规则。
        if (registry == ModelRegistry::legacy && registered_model(d) && ref.expected_type == "graph" &&
            ref.path.find("/components/") != std::string::npos)
            require(s.documents.at(ref.target).body.at("graphType") == "behavior", "INVALID_REFERENCE");
    }
    for (const auto& [id,d]:s.documents) if (registered_model(d) && (d.kind=="scene" || d.kind=="prefab"))
        for (const auto& entity:d.body.at("entities")) for (const auto& component:entity.at("components"))
            if (component.at("type")=="graph.behavior") {
                const auto& data=component.at("data");
                const auto& graph=s.documents.at(text(data.at("graph").at("id")));
                require(graph.schema==component.at("schemaVersion") && graph.body.at("graphType")=="behavior","INVALID_REFERENCE");
                if(graph.schema==2) {
                    require(graph.body.at("executionDomain")=="game_client","INVALID_REFERENCE");
                    const auto& selected=data.at("defaultEntryId");
                    const auto& entries=graph.body.at("entries");
                    require(selected.is_null() || std::find(entries.begin(),entries.end(),selected)!=entries.end(),"INVALID_REFERENCE");
                }
                const auto& variables=graph.body.at("variables");
                for (auto value=data.at("initialVariables").begin();value!=data.at("initialVariables").end();++value)
                {
                    require(uuid(value.key()) && variables.contains(value.key()),"TYPE_MISMATCH");
                    const auto& declared=variables.at(value.key()).at("value");
                    require(declared.at("type")==value.value().at("type"),"TYPE_MISMATCH");
                    if(declared.at("type")=="list")require(declared.at("elementType")==value.value().at("elementType"),"TYPE_MISMATCH");
                    if(declared.at("type")=="map")require(declared.at("valueType")==value.value().at("valueType"),"TYPE_MISMATCH");
                }
            }
    // C 的几何及资源规则依赖完整候选，须等全局身份和引用全部解析完再执行。
    if(registry==ModelRegistry::fps_rules || registry==ModelRegistry::fps_rules_v2)fps_rules::validate_links(s);
    if(includes_maps(registry))map_model::validate_state(s);
    if(registry==ModelRegistry::motion)motion_registry::validate_links(s);
    if(includes_animation(registry))animation_model::validate_state(s,registry);
}
void apply_operations(State& s, const Json& operations) {
    for (const auto& op : operations) {
        const auto id = text(op.at("documentId")); const auto kind = text(op.at("kind"));
        if (kind == "create_document") {
            require(!s.documents.contains(id), "INVALID_REFERENCE");
            Document document{id,"",text(op.at("documentKind")),"",op.at("schemaVersion").get<int>(),op.at("body")};
            if(document.kind=="motion.space") {
                require(motion_model::supports(document) && motion_registry::bound_hash(),"UNSUPPORTED_SCHEMA");
                require(s.format==2,"FORMAT_UPGRADE_REQUIRED");
            }
            if(fps_rules::supports(document))fps_rules::validate(document);
            if(scene3d_model::supports(document)) {
                require(scene3d_model::available() && s.format==2,"UNSUPPORTED_SCHEMA");
                scene3d_model::canonicalize(document);
            }
            if(export_config(document)) {
                // 离线导出文档只有注册表 D 可写，不能落入旧格式的通用创建分支。
                const auto registry=active_author_registry();
                require(registry==ModelRegistry::public_offline || includes_animation(registry),"UNSUPPORTED_SCHEMA");
                require(s.format==2,"FORMAT_UPGRADE_REQUIRED");
            }
            if(map_model::supports(document)) {
                require(includes_maps(active_author_registry()),"UNSUPPORTED_SCHEMA");
                require(s.format==2,"FORMAT_UPGRADE_REQUIRED");
            }
            s.documents.emplace(id,std::move(document));
        } else {
            require(s.documents.contains(id), "NOT_FOUND");
            auto& d = s.documents.at(id); require(known_document(d), "UNSUPPORTED_SCHEMA");
            if (kind == "delete_document") { s.documents.erase(id); continue; }
            const auto parts = field_path(d, text(op.at("path")),kind=="remove_field");
            Json* parent = &d.body;
            for (std::size_t i = 0; i + 1 < parts.size(); ++i) {
                if(parent->is_array()) {
                    const auto index=std::stoull(parts[i]);
                    require(std::to_string(index)==parts[i] && index<parent->size(),"INVALID_PATH");
                    parent = &parent->at(index);
                    continue;
                }
                require(parent->is_object() && parent->contains(parts[i]), "INVALID_PATH");
                parent = &parent->at(parts[i]);
            }
            require(parent->is_object(), "INVALID_PATH");
            if (kind == "set_field") (*parent)[parts.back()] = op.at("value");
            else { require(parent->erase(parts.back()) == 1, "INVALID_PATH"); }
            if(scene3d_model::supports(d))scene3d_model::canonicalize(d);
        }
    }
}
Json delta(const State& before, const State& after) {
    Json result = {{"documentHeads", Json::object()}, {"assetHeads", Json::object()}};
    for (const auto& [id,d] : before.documents) if (!after.documents.contains(id)) result["documentHeads"][id] = nullptr;
    for (const auto& [id,d] : after.documents)
        if (!before.documents.contains(id) || before.documents.at(id).version != d.version) result["documentHeads"][id] = d.version;
    if (after.format == 2) {
        result["dataVersion"] = 2;
        for (const auto& id : before.assets) if (!after.assets.contains(id)) result["assetHeads"][id] = nullptr;
        for (const auto& [id,asset] : after.asset_versions)
            if (!before.asset_versions.contains(id) || before.asset_versions.at(id).version != asset.version)
                result["assetHeads"][id] = asset.version;
    } else {
        for (const auto& id : before.assets) if (!after.assets.contains(id)) result["assetHeads"][id] = false;
        for (const auto& id : after.assets) if (!before.assets.contains(id)) result["assetHeads"][id] = true;
    }
    return result;
}
Json manifest(const State& state, const std::string& project, const std::string& branch, std::int64_t revision,ModelRegistry registry,
                             const std::string& schema_catalog_hash) {
    if (state.format == 2) {
        // 历史行按原摘要重建 manifest；scene3d 枚举会解析到现行哈希，不能让重建覆盖历史身份。
        Json m = {{"manifestFormat",2},{"projectId",project},{"branchId",branch},{"headRevision",std::to_string(revision)},
            {"projectFormat",2},{"schemaCatalogHash",schema_catalog_hash.empty()?Json(registry_hash(registry)):Json(schema_catalog_hash)},
            {"documents",Json::array()},{"assets",Json::array()}};
        for (const auto& [id,d] : state.documents) m["documents"].push_back({{"documentId",id},{"versionId",d.version},
            {"kind",d.kind},{"schemaVersion",d.schema},{"contentHash",d.content_hash}});
        for (const auto& [id,asset] : state.asset_versions) m["assets"].push_back({{"assetId",id},{"assetVersionId",asset.version},
            {"contentHash",asset.content_hash},{"metadataHash",asset.metadata_hash.empty()?hash(asset.metadata.dump()):asset.metadata_hash}});
        return m;
    }
    Json m = {{"formatVersion",1},{"projectId",project},{"branchId",branch},{"revision",std::to_string(revision)},
              {"documents",Json::array()},{"assets",Json::array()}};
    for (const auto& [id,d] : state.documents) m["documents"].push_back({{"id",id},{"versionId",d.version},{"hash",d.content_hash}});
    return m;
}
}
