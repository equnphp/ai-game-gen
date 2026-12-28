// Schema决定结构，领域规则另外校验；extensions不参与引用扫描或可执行语义。
#include "core/document/motion_model.hpp"
#include "core/document/motion_registry.hpp"
#include "core/document/model_v2.hpp"
#include "core/document/map_model.hpp"
#include "core/document/scene3d_model.hpp"
#include "core/document/scene3d_fps.hpp"
#include "core/document/animation_registry.hpp"
#include "core/document/animation_model.hpp"
#include "engine/math2d.hpp"
#include "engine/input.hpp"
#include "engine/graph.hpp"
#include "engine/catalog.hpp"
#include "core/assets/logical_path.hpp"
#include "core/assets/metadata.hpp"
#include "contracts.hpp"
#include <algorithm>
#include <set>

namespace gg {
namespace {
constexpr std::string_view map_registry_expected="sha256:670664d189c59131d3fb2e54b74ef7b5e1b6f4dc7452cd6018dc00de4d0d2f19";
const Json& map_schema() {static const auto value=parse(map_documents_json,1048576);return value;}
const Json& map_registration() {static const auto value=parse(map_registration_json,1048576);return value;}
const Json& export_schema() {static const auto value=parse(public_export_schema_json);return value;}
const Json& old_export_schema() {
    static const Json value=[] {
        Json schema=parse(export_schema_json);
        require(schema.at("x-family")=="PRJ","UNSUPPORTED_SCHEMA");
        schema.erase("x-family");
        return schema;
    }();
    return value;
}
const Json& export_rules() {static const auto value=parse(public_export_rules_json);return value;}
const std::optional<std::string>& bound_map_registry() {
    static const auto result=[]()->std::optional<std::string> {
        if(!map_registry_bound)return std::nullopt;
        try {
            // 三份增量材料以及父 B 身份都须与原字节冻结预像吻合。
            const auto digest=hash(map_registry_json);
            if(digest!=map_registry_expected)return std::nullopt;
            const auto preimage=parse(map_registry_json);
            const auto& artifacts=preimage.at("artifacts");
            if(preimage.at("baseRegistryHash")!=registry_hash(ModelRegistry::graph2) ||
                preimage.at("coreProtocol")!="1.1" ||
                artifacts.at("documents.schema.json")!=hash(map_documents_json) ||
                artifacts.at("registration.json")!=hash(map_registration_json) ||
                artifacts.at("RULES.md")!=hash(map_rules_bytes))return std::nullopt;
            const auto& rules=map_registration().at("documentKinds");
            const auto& branches=map_schema().at("oneOf");
            if(!rules.is_array() || !branches.is_array() || rules.size()!=5 || branches.size()!=rules.size())
                return std::nullopt;
            std::set<std::string> kinds;
            for(const auto& rule:rules) {
                Document doc;doc.kind=text(rule.at("kind"));doc.schema=rule.at("schemaVersion").get<int>();
                const auto at=Json::json_pointer(text(rule.at("schemaPointer")));
                const auto& shape=map_schema().at(at).at("properties");
                if(doc.schema!=1 || !kinds.insert(doc.kind).second || !map_model::supports(doc) ||
                    shape.at("kind").at("const")!=doc.kind || shape.at("schemaVersion").at("const")!=doc.schema)
                    return std::nullopt;
            }
            return digest;
        } catch(const Json::exception&) {return std::nullopt;}
          catch(const Error&) {return std::nullopt;}
    }();
    return result;
}
}
namespace {
const std::optional<std::string>& bound_export_registry() {
    static const auto result=[]()->std::optional<std::string> {
        const auto& parent=bound_map_registry();
        if(!parent || export_registry_json[0]==0)return std::nullopt;
        const auto preimage=parse(export_registry_json);
        const auto digest=hash(export_registry_json);
        require(digest=="sha256:3e3149a321ea5ffcc145a9a090f4bdce55bb7f3e299ecf3cf7b942905a0541b4" &&
            preimage.at("baseRegistryHash")==*parent && preimage.at("schemaSha256")==hash(export_schema_json) &&
            preimage.at("registrationSha256")==hash(export_registration_json),"UNSUPPORTED_SCHEMA");
        return digest;
    }();
    return result;
}
}
const Json& model_schema() { static const auto value = parse(document_schema_v2, 1048576); return value; }
std::string model_catalog_hash() {
    // 旧注册哈希继续读取冻结的资产目录；新model Schema只用于新资源校验。
    static const auto value=[] {
        const auto legacy = parse(legacy_registry_json);
        return hash(Json{{"documents",model_schema()},{"nodeCatalogHash",compiler::node_catalog_hash()},
            {"assetMetadata",legacy.at("assetMetadata")},{"importProfiles",legacy.at("importProfiles")},
            {"pathKeyVersion",path_key_version},{"semanticRulesVersion","core-model.2"}}.dump());
    }();
    return value;
}
const std::string& registry_hash(ModelRegistry registry) {
    // 历史目录仍须由旧模型可重建；B 精确绑定本机实际嵌入的作者、组件和编译合同。
    static const auto legacy=[] {
        auto digest=hash(legacy_registry_json);
        require(digest==model_catalog_hash(),"UNSUPPORTED_SCHEMA");
        return digest;
    }();
    if(registry==ModelRegistry::legacy)return legacy;
    static const auto graph2=[] {
        const auto spec=parse(st01_registry_json);
        const auto& profiles=spec.at("compileProfiles");
        require(spec.at("baseRegistryHash")==legacy && spec.at("authorGraph2SchemaSha256")==hash(graph2_author_json) &&
            spec.at("behavior2SchemaSha256")==hash(behavior2_json) && profiles.at(0).at("catalogHash")==compiler::node_catalog_hash() &&
            profiles.at(1).at("catalogHash")==contracts::graph2_nodes_hash() &&
            profiles.at(1).at("compileSchemaSha256")==hash(graph2_compile_json),"UNSUPPORTED_SCHEMA");
        return hash(st01_registry_json);
    }();
    if(registry==ModelRegistry::graph2)return graph2;
    if(registry==ModelRegistry::public_offline) {
        static const std::string identity=[&]{
            const auto preimage=parse(public_registry_json);
            const auto result=hash(public_registry_json);
            require(result=="sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec" &&
                preimage.at("baseRegistryHash")==graph2 && preimage.at("exportModelSha256")==hash(public_export_model_json) &&
                hash(public_export_schema_json)=="sha256:5f2d807ca6a0531fbe94e40511e46b3501c417ae18f8eb297d002742a45cee30" &&
                hash(public_export_rules_json)=="sha256:48e7d78dcf92b8e202fc7952a89d96c8e5ad732f4811564a6ad48ee7fc910e1f","UNSUPPORTED_SCHEMA");
            return result;
        }();
        return identity;
    }
    if(registry==ModelRegistry::motion) {
        const auto& identity=motion_registry::bound_hash();
        require(identity.has_value(),"UNSUPPORTED_SCHEMA");
        return *identity;
    }
    if(includes_animation(registry)) {
        const auto& value=registry==ModelRegistry::animation_2
            ? animation_registry::bound_tint_registry_hash() : animation_registry::bound_registry_hash();
        require(value.has_value(),"UNSUPPORTED_SCHEMA");
        return *value;
    }
    if(registry==ModelRegistry::fps_rules)return fps_rules::identity();
    if(registry==ModelRegistry::fps_rules_v2)return fps_rules::identity_v2();
    if(registry==ModelRegistry::fps_rules_v3)return fps_rules::identity_v3();
    if(registry==ModelRegistry::fps_rules_v4)return fps_rules::identity_v4();
    if(registry==ModelRegistry::fps_rules_v5)return fps_rules::identity_v5();
    if(registry==ModelRegistry::scene3d) {
        const auto& scene3d=scene3d_model::bound_registry_hash();
        require(scene3d.has_value(),"UNSUPPORTED_SCHEMA");
        return *scene3d;
    }
    if(registry==ModelRegistry::project_export) {
        const auto& config=bound_export_registry();require(config.has_value(),"UNSUPPORTED_SCHEMA");return *config;
    }
    const auto& map=bound_map_registry();
    require(map.has_value(),"UNSUPPORTED_SCHEMA");
    return *map;
}
ModelRegistry active_author_registry() {
    if(animation_registry::bound_tint_registry_hash())return ModelRegistry::animation_2;
    return animation_registry::bound_registry_hash() ? ModelRegistry::animation_1 : ModelRegistry::public_offline;
}
std::optional<ModelRegistry> registry_from_hash(std::string_view digest) {
    if(digest==registry_hash(ModelRegistry::public_offline))return ModelRegistry::public_offline;
    if(const auto& animation=animation_registry::bound_registry_hash();animation && digest==*animation)return ModelRegistry::animation_1;
    if(const auto& motion=motion_registry::bound_hash();motion && digest==*motion)return ModelRegistry::motion;
    if(const auto& tint=animation_registry::bound_tint_registry_hash();tint && digest==*tint)return ModelRegistry::animation_2;
    // 三条 scene3d 注册（现行与两条历史行）都识别为 scene3d；写入恒取现行哈希（registry_hash）。
    if(scene3d_model::available() && digest==fps_rules::identity())return ModelRegistry::fps_rules;
    if(scene3d_model::available() && digest==fps_rules::identity_v2())return ModelRegistry::fps_rules_v2;
    if(scene3d_model::available() && digest==fps_rules::identity_v3())return ModelRegistry::fps_rules_v3;
    if(scene3d_model::available() && digest==fps_rules::identity_v4())return ModelRegistry::fps_rules_v4;
    if(scene3d_model::available() && digest==fps_rules::identity_v5())return ModelRegistry::fps_rules_v5;
    if(scene3d_model::known_registry_hash(std::string(digest)))return ModelRegistry::scene3d;
    if(digest==registry_hash(ModelRegistry::legacy))return ModelRegistry::legacy;
    if(digest==registry_hash(ModelRegistry::graph2))return ModelRegistry::graph2;
    const auto& map=bound_map_registry();
    if(map && digest==*map)return ModelRegistry::text_map;
    const auto& config=bound_export_registry();
    if(config && digest==*config)return ModelRegistry::project_export;
    return std::nullopt;
}
Json node_catalogs() {
    auto profiles=parse(st01_registry_json).at("compileProfiles");
    profiles.at(0)["requiredCapabilities"]={"graph1.base.v1"};
    profiles.at(1).erase("compileSchemaSha256");
    profiles.at(1)["requiredCapabilities"]={"graph2.events.v1","scene.transform.v1"};
    return profiles;
}
namespace {
bool component_container(const Document& doc) {
    // format2 注册的是 scene@2 和 prefab@1，两者使用同一套组件定义。
    return (doc.kind=="scene" && doc.schema==2) || (doc.kind=="prefab" && doc.schema==1);
}
}
ModelRegistry minimum_registry(const State& state, ModelRegistry generation) {
    const bool publish=generation==ModelRegistry::public_offline || generation==ModelRegistry::scene3d || includes_animation(generation);
    // 组件即使停用也选动画注册；未登记的 3D 混合状态不能写入。
    bool animation=false, tint=false, scene3d=false, motion=false;
    std::optional<ModelRegistry> fps;
    for(const auto& [id,doc]:state.documents) {
        motion |= motion_model::supports(doc);
        animation |= animation_model::supports(doc);
        tint |= animation_model::has_tint_track(doc);
        if(fps_rules::supports(doc)) {
            // 每个规则文档先核对代次，不能按遍历顺序选择最后一个。
            const auto row=fps_registry(doc.schema);
            require(!fps || *fps==row,"UNSUPPORTED_SCHEMA");
            fps=row;
        }
        scene3d |= scene3d_model::supports(doc);
        if(doc.kind!="scene" || doc.schema!=2)continue;
        // 选表可收到未校验候选；完整结构仍由作者 Schema 提供错误定位。
        const auto entities=doc.body.find("entities");
        if(entities==doc.body.end() || !entities->is_object())continue;
        for(const auto& entity:*entities) {
            const auto components=entity.find("components");
            if(components==entity.end() || !components->is_object())continue;
            unsigned sprites=0;
            for(const auto& component:*components) {
                if(!component.is_object())continue;
                const auto type=component.value("type",Json(nullptr));
                animation |= type=="animation.player";
                if(type=="sprite2d" && component.value("schemaVersion",Json(nullptr))==1)++sprites;
            }
            // 禁用精灵仍占用作者组件身份，与启用状态共用子注册。
            tint |= sprites>1;
        }
    }
    require(!((animation || tint) && scene3d),"UNSUPPORTED_SCHEMA");
    // 以完整候选选最小行。首建和末删只影响新快照，不改变原提案锁住的基版。
    if(motion) {
        require(state.format==2 && !scene3d && !fps,"UNSUPPORTED_SCHEMA");
        return ModelRegistry::motion;
    }
    if(fps) {
        require(scene3d && state.format==2,"INVALID_REFERENCE");
        return *fps;
    }
    if(tint)return ModelRegistry::animation_2;
    if(animation)return ModelRegistry::animation_1;
    if(scene3d)return ModelRegistry::scene3d;
    // 先判定 D 的存在，顺序不受工程里地图或行为图 UUID 排序影响。
    for(const auto& entry:state.documents)if(export_config(entry.second))return publish?ModelRegistry::public_offline:ModelRegistry::project_export;
    // 独立地图文档也要求 C；其优先级不能被更早遇到的 Graph2 遮盖。
    for(const auto& [id,doc]:state.documents)
        if(map_model::supports(doc))return publish?ModelRegistry::public_offline:ModelRegistry::text_map;
    for(const auto& [id,doc]:state.documents) {
        if(doc.kind=="graph" && doc.schema==2)return ModelRegistry::graph2;
        if(!component_container(doc))continue;
        const auto entities=doc.body.find("entities");
        if(entities==doc.body.end() || !entities->is_object())continue;
        for(const auto& entity:*entities) {
            const auto components=entity.find("components");
            if(components==entity.end() || !components->is_object())continue;
            for(const auto& component:*components)
                if(component.contains("type") && component.at("type")=="graph.behavior" &&
                    component.contains("schemaVersion") && component.at("schemaVersion")==2)return ModelRegistry::graph2;
        }
    }
    return ModelRegistry::legacy;
}
namespace {
// 将来源合同作为一个命名子树嵌入描述结果，局部引用仍指向该合同自己的定义。
void nest_component_refs(Json& schema) {
    if(schema.is_object() && schema.contains("$ref")) {
        const auto ref=text(schema.at("$ref"));
        require(ref.starts_with("#/$defs/"),"UNSUPPORTED_SCHEMA");
        schema["$ref"]="#/$defs/behavior2"+ref.substr(1);
    }
    if(schema.is_structured())for(auto& child:schema)nest_component_refs(child);
}
const Json& scene_schema() {
    static const auto value=[]{
        auto schema=model_schema(),component=parse(behavior2_json);
        component.erase("$id");component.erase("$schema");
        nest_component_refs(component);
        schema["$defs"]["behavior2"]=std::move(component);
        schema["$defs"]["component"]["oneOf"].push_back({{"$ref","#/$defs/behavior2"}});
        return schema;
    }();
    return value;
}
const Json& animation_clip_schema() {
    static const auto value=[] {
        auto author=animation_registry::author_schema();
        auto clip=author.at("$defs").at("clip");
        require(clip.at("x-family")=="ANIM","UNSUPPORTED_SCHEMA");
        clip.erase("x-family");
        clip["$defs"]=author.at("$defs");
        clip["$defs"].erase("clip");
        return clip;
    }();
    return value;
}
const Json& animation_scene_schema() {
    static const auto value=[] {
        auto schema=scene_schema();
        schema["$defs"]["animationPlayer1"]=animation_registry::author_schema().at("$defs").at("player");
        schema["$defs"]["component"]["oneOf"].push_back({{"$ref","#/$defs/animationPlayer1"}});
        return schema;
    }();
    return value;
}
const Json& schema_root(const Document& doc,ModelRegistry registry=active_author_registry()) {
    if(animation_model::supports(doc))return animation_clip_schema();
    if(includes_animation(registry) && doc.kind=="scene" && doc.schema==2)return animation_scene_schema();
    if(export_config(doc))return export_schema();
    if(map_model::supports(doc))return map_schema();
    if(doc.kind=="graph" && doc.schema==2) {
        static const auto author=parse(graph2_author_json,1048576);
        return author;
    }
    return component_container(doc)?scene_schema():model_schema();
}
const Json* descriptor(const Document& doc) {
    if(export_config(doc))return &export_schema();
    const auto& root=schema_root(doc);
    if((doc.kind=="graph" && doc.schema==2) || animation_model::supports(doc))return &root;
    for (const auto& schema : root.at("oneOf")) {
        const auto& properties = schema.at("properties");
        if (properties.at("kind").at("const") == doc.kind && properties.at("schemaVersion").at("const") == doc.schema)
            return &schema;
    }
    return nullptr;
}
const Json& resolve(const Json& schema,const Json& root) {
    if (!schema.contains("$ref")) return schema;
    const auto ref = text(schema.at("$ref"));
    require(ref.starts_with("#/"), "UNSUPPORTED_SCHEMA");
    return root.at(Json::json_pointer(ref.substr(1)));
}
std::string pointer_token(const std::string& key) {
    return (Json::json_pointer()/key).to_string().substr(1);
}
std::string author_value_references(const Json&,const std::string&,std::vector<Reference>&,unsigned);
void typed_references(const Json& value, const std::string& path, std::vector<Reference>& output,bool scene=false) {
    if(scene && value.is_object() && value.contains("type") && value.at("type")=="graph.behavior" && value.value("schemaVersion",0)==2) {
        const auto& data=value.at("data");
        const auto graph=text(data.at("graph").at("id"));
        typed_references(data.at("graph"),path+"/data/graph",output);
        if(!data.at("defaultEntryId").is_null())output.push_back({path+"/data/defaultEntryId","subobject",text(data.at("defaultEntryId")),"graph.node",graph});
        for(const auto& [id,typed]:data.at("initialVariables").items()) {
            const auto key=path+"/data/initialVariables/"+id;
            output.push_back({key,"subobject",id,"graph.variable",graph});
            author_value_references(typed,key,output,0);
        }
        return;
    }
    if (value.is_object() && value.contains("kind") && value.contains("scopeDocumentId") &&
        value.contains("id") && value.contains("type") && value.size() == 4) {
        const auto kind = text(value.at("kind"));
        const auto scope = value.at("scopeDocumentId");
        require((kind == "entity" || kind == "subobject") ? scope.is_string() : scope.is_null(), "INVALID_REFERENCE");
        output.push_back({path,kind,text(value.at("id")),text(value.at("type")),scope.is_null()?"":text(scope)});
        return;
    }
    if (value.is_object()) for (auto it = value.begin(); it != value.end(); ++it) {
        if (it.key() != "extensions") typed_references(it.value(), path + "/" + pointer_token(it.key()), output,scene);
    }
    else if (value.is_array()) for (std::size_t i = 0; i < value.size(); ++i)
        typed_references(value[i], path + "/" + std::to_string(i), output,scene);
}
void check_value_type(std::string_view type,unsigned depth) {
    // 空集合也必须带完整的子类型；不从内容猜测。每层集合计入八层上限。
    while(type.starts_with("list<") || type.starts_with("map<")) {
        require(depth++<8,"LIMIT_EXCEEDED");
        require(type.ends_with('>'),"TYPE_MISMATCH");
        type.remove_prefix(type.starts_with("list<")?5:4);type.remove_suffix(1);
    }
    static const std::set<std::string_view> values{"bool","i32","f64","string","vec2","entity","asset","document","subobject"};
    require(values.contains(type),"TYPE_MISMATCH");
}
std::string author_value_references(const Json& typed,const std::string& path,std::vector<Reference>& refs,unsigned depth) {
    const auto type=text(typed.at("type"));
    const auto& value=typed.at("value");
    require(type!="record","UNSUPPORTED_SCHEMA"); // 当前注册表没有已登记的 record Schema。
    if(type=="list" || type=="map") {
        require(depth<8,"LIMIT_EXCEEDED");
        const auto concrete=text(typed.at(type=="list"?"elementType":"valueType"));
        check_value_type(concrete,depth+1);
        for(const auto& [key,child]:value.items()) {
            const auto actual=author_value_references(child,path+"/value/"+pointer_token(key),refs,depth+1);
            require(actual==concrete,"TYPE_MISMATCH");
        }
        return type+"<"+concrete+">";
    } else if((type=="entity" || type=="asset" || type=="document" || type=="subobject") && !value.is_null()) {
        require(value.at("kind")==type,"INVALID_REFERENCE");
        typed_references(value,path+"/value",refs);
    }
    return type;
}
void reference_type(const Json& value, const char* kind, const char* type) {
    if (value.is_null()) return;
    require(value.at("kind") == kind && value.at("type") == type, "INVALID_REFERENCE");
}
void scene_rules(const Document& doc,ModelRegistry registry) {
    const auto& body = doc.body;
    const auto& entities = body.at("entities");
    require(!body.at("planes").empty(), "INVALID_REFERENCE");
    unsigned main_cameras = 0;
    for (auto entity = entities.begin(); entity != entities.end(); ++entity) {
        const auto& value = entity.value();
        const auto& transform = value.at("transform");
        require(transform.at("scaleX").get<double>() != 0 && transform.at("scaleY").get<double>() != 0, "TYPE_MISMATCH");
        const auto& spatial = value.at("spatial");
        require(body.at("planes").contains(text(spatial.at("planeId"))) &&
            spatial.at("vertical").at("min").get<double>() <= spatial.at("vertical").at("max").get<double>(), "INVALID_REFERENCE");
        // 父链只在本场景内解析，不能借跨文档引用绕开树约束。
        std::set<std::string> chain{entity.key()};
        auto parent = value.at("parentId");
        while (!parent.is_null()) {
            const auto id = text(parent);
            require(entities.contains(id) && chain.insert(id).second, "DEPENDENCY_CYCLE");
            parent = entities.at(id).at("parentId");
        }
        std::set<std::string> singleton_types;
        unsigned enabled_players=0;
        for (auto component = value.at("components").begin(); component != value.at("components").end(); ++component) {
            const auto& c = component.value();
            require(c.at("id") == component.key(), "INVALID_REFERENCE");
            const auto type = text(c.at("type"));
            const auto& data = c.at("data");
            const bool multiple_sprites=includes_tint(registry) && doc.kind=="scene" &&
                doc.schema==2 && type=="sprite2d" && c.at("schemaVersion")==1;
            if (type != "graph.behavior" && type != "audio.source" && type != "physics.collider2d" &&
                type != "animation.player" && !multiple_sprites)
                require(singleton_types.insert(type).second, "INVALID_REFERENCE");
            if(type=="animation.player" && c.at("enabled").get<bool>())require(++enabled_players<=1,"INVALID_REFERENCE");
            if (type == "sprite2d") reference_type(data.at("asset"), "asset", "image");
            if (type == "camera2d") {
                reference_type(data.at("followEntity"), "entity", "entity");
                if (c.at("enabled").get<bool>() && data.at("main").get<bool>()) ++main_cameras;
            }
            if (type == "graph.behavior") reference_type(data.at("graph"), "document", "graph");
            if (type == "input.controller") reference_type(data.at("map"), "document", "input.map");
            if (type == "audio.source") {
                // audio.source@1 的 clip 只接 {kind:"asset",id,type:"audio",scopeDocumentId:null}（裁定
                // scene3d-wav-compatibility.1 第 1 条）：document/entity/subobject、错误类型、空 clip 或非空
                // scope 都拒绝；audio.source@2 的 document/audio.clip 形态仅预留，未注册前不得写入。
                const auto& clip = data.at("clip");
                require(clip.is_object() && clip.size() == 4 && text(clip.at("kind")) == "asset" &&
                    text(clip.at("type")) == "audio" && clip.at("scopeDocumentId").is_null() &&
                    uuid(text(clip.at("id"))), "INVALID_REFERENCE");
            }
            if (type == "physics.collider2d") {
                reference_type(data.at("material"), "document", "physics.material");
                if (data.at("shape") == "box") require(data.at("size").at("x").get<double>() > 0 &&
                    data.at("size").at("y").get<double>() > 0, "TYPE_MISMATCH");
                if (data.at("shape") == "circle") require(data.at("radius").get<double>() > 0, "TYPE_MISMATCH");
                if (data.at("shape") == "polygon") {
                    std::vector<engine::Vec2> vertices;
                    for (const auto& point : data.at("vertices")) vertices.push_back({point.at("x"),point.at("y")});
                    require(engine::simple_polygon(vertices) && engine::convex_polygon(vertices), "TYPE_MISMATCH");
                }
            }
        }
    }
    require(main_cameras <= 1, "INVALID_REFERENCE");
    if (doc.kind == "prefab") {
        const auto root = text(body.at("rootEntityId"));
        require(entities.contains(root) && entities.at(root).at("parentId").is_null(), "INVALID_REFERENCE");
        for (auto it = entities.begin(); it != entities.end(); ++it) {
            auto ancestor = it.key();
            while (!entities.at(ancestor).at("parentId").is_null()) ancestor = text(entities.at(ancestor).at("parentId"));
            require(ancestor == root, "INVALID_REFERENCE");
        }
    }
}
}
bool registered_model(const Document& doc) { return motion_model::supports(doc) || fps_rules::supports(doc) || scene3d_model::supports(doc) || animation_model::supports(doc) || descriptor(doc) != nullptr; }
void validate_model(const Document& doc,ModelRegistry registry) {
    require(uuid(doc.id) && registered_model(doc), "UNSUPPORTED_SCHEMA");
    if(motion_model::supports(doc)) {
        require(registry==ModelRegistry::motion && motion_registry::bound_hash(),"UNSUPPORTED_SCHEMA");
        motion_model::validate(doc);
        return;
    }
    if(fps_rules::supports(doc)) {
        require(registry==fps_registry(doc.schema) && scene3d_model::available(),"UNSUPPORTED_SCHEMA");
        fps_rules::validate(doc); return;
    }
    if(scene3d_model::supports(doc)) {
        require(registry==ModelRegistry::scene3d || is_fps_registry(registry) || registry==ModelRegistry::public_offline,"UNSUPPORTED_SCHEMA");
        scene3d_model::validate(doc);
        return;
    }
    require(doc.body.dump().size() <= 1048576, "LIMIT_EXCEEDED");
    if(animation_model::supports(doc)) {
        require(includes_animation(registry),"UNSUPPORTED_SCHEMA");
        schema_check(Json{{"kind",doc.kind},{"schemaVersion",doc.schema},{"body",doc.body}},animation_clip_schema());
        animation_model::validate(doc,registry);
        return;
    }
    if(export_config(doc)) {
        require(registry==ModelRegistry::project_export || registry==ModelRegistry::public_offline || includes_animation(registry),"UNSUPPORTED_SCHEMA");
        // 存储摘要选定原读者，D 必须实际具备冻结资料，不能用 E 解释历史 D 正文。
        const bool historical=registry==ModelRegistry::project_export;
        if(historical)require(bound_export_registry().has_value(),"UNSUPPORTED_SCHEMA");
        schema_check(Json{{"kind",doc.kind},{"schemaVersion",doc.schema},{"body",doc.body}},historical?old_export_schema():export_schema());
        const auto& body=doc.body;
        if(historical){
            static const Json old_rules=parse(export_registration_json);
            require(old_rules.at("targetProfile").at(text(body.at("target")))==body.at("profileId"),"TYPE_MISMATCH");
        }else require(export_rules().at("targetProfiles").at(text(body.at("target")))==body.at("profileId"),"TYPE_MISMATCH");
        require(body.at("display").at("width")>0 && body.at("display").at("height")>0,"TYPE_MISMATCH");
        if(body.at("target")=="apk"){
            const auto package=text(body.at("identity").at("packageId"));
            bool first=true,dot=false;
            for(char c:package){
                const bool alpha=(c>='a'&&c<='z')||(c>='A'&&c<='Z');
                if(c=='.'){require(!first,"TYPE_MISMATCH");dot=true;first=true;continue;}
                require(alpha||(!first&&((c>='0'&&c<='9')||c=='_')),"TYPE_MISMATCH");first=false;
            }
            require(dot&&!first&&body.at("identity").at("versionCode")>0,"TYPE_MISMATCH");
        }
        return;
    }
    if(map_model::supports(doc)) {
        // 历史 A/B 即使在支持 C 的构建中也只由原版读者解释。
        require(includes_maps(registry),"UNSUPPORTED_SCHEMA");
        map_model::validate(doc);
        return;
    }
    const auto& root=registry==ModelRegistry::legacy?model_schema():schema_root(doc,registry);
    // 图分析器自带完整作者格式校验，仅在历史 A 读者下另行限定旧格式。
    if(doc.kind!="graph" || registry==ModelRegistry::legacy)
        schema_check(Json{{"kind",doc.kind},{"schemaVersion",doc.schema},{"body",doc.body}},root);
    if (doc.kind == "scene" || doc.kind == "prefab") scene_rules(doc,registry);
    if (doc.kind == "input.map") {
        runtime::validate_input_map(doc.body);
    }
    if (doc.kind == "graph") (void)compiler::analyze_graph({doc.id,doc.version,doc.schema,doc.body});
    // 结构中所有引用都要经过同一个解析器，包括TypedValue里的引用。
    (void)model_references(doc);
}
std::vector<ObjectIdentity> model_identities(const Document& doc) {
    if(scene3d_model::supports(doc))return scene3d_model::identities(doc);
    if(motion_model::supports(doc))return motion_model::identities(doc);
    if(map_model::supports(doc))return map_model::identities(doc);
    std::vector<ObjectIdentity> output;
    auto collect = [&](const Json& map, const std::string& kind, const std::string& type) {
        for (auto it = map.begin(); it != map.end(); ++it) output.push_back({it.key(),kind,type,doc.id});
    };
    if (doc.kind == "scene" || doc.kind == "prefab") {
        collect(doc.body.at("planes"), "subobject", "scene.plane");
        collect(doc.body.at("entities"), "entity", "entity");
        for (const auto& entity : doc.body.at("entities"))
            for (auto c = entity.at("components").begin(); c != entity.at("components").end(); ++c)
                output.push_back({c.key(),"subobject",text(c.value().at("type")),doc.id});
    }
    if (doc.kind == "graph") {
        collect(doc.body.at("variables"), "subobject", "graph.variable");
        collect(doc.body.at("nodes"), "subobject", "graph.node");
        collect(doc.body.at("edges"), "subobject", "graph.edge");
    }
    if (doc.kind == "input.map") collect(doc.body.at("actions"), "subobject", "input.action");
    return output;
}
std::vector<Reference> model_references(const Document& doc) {
    if(fps_rules::supports(doc))return fps_rules::references(doc);
    if(scene3d_model::supports(doc))return scene3d_model::references(doc);
    if(animation_model::supports(doc))return animation_model::references(doc);
    if(export_config(doc))return {{"/entryScene","document",text(doc.body.at("entryScene").at("id")),"scene",""}};
    if(motion_model::supports(doc))return motion_model::references(doc);
    if(map_model::supports(doc))return map_model::references(doc);
    std::vector<Reference> output;
    if(doc.kind=="graph" && doc.schema==2) {
        // 只在作者值槽中解释引用。集合内名为 extensions 的键仍有普通数据语义。
        for(const auto& [id,variable]:doc.body.at("variables").items())
            author_value_references(variable.at("value"),"/variables/"+id+"/value",output,0);
        for(const auto& [id,node]:doc.body.at("nodes").items())
            for(const auto& [key,value]:node.at("parameters").items())
                author_value_references(value,"/nodes/"+id+"/parameters/"+pointer_token(key),output,0);
    } else typed_references(doc.body,"",output,component_container(doc));
    if (doc.kind == "project.settings") output.push_back({"/defaultSceneId","document",text(doc.body.at("defaultSceneId")),"",""});
    if (doc.kind == "scene" || doc.kind == "prefab") {
        for (auto entity = doc.body.at("entities").begin(); entity != doc.body.at("entities").end(); ++entity) {
            const auto path = "/entities/" + entity.key();
            if (!entity.value().at("parentId").is_null()) output.push_back({path+"/parentId","entity",text(entity.value().at("parentId")),"entity",doc.id});
            output.push_back({path+"/spatial/planeId","subobject",text(entity.value().at("spatial").at("planeId")),"scene.plane",doc.id});
        }
        if (doc.kind == "prefab") output.push_back({"/rootEntityId","entity",text(doc.body.at("rootEntityId")),"entity",doc.id});
    }
    if (doc.kind == "graph") {
        for (auto edge = doc.body.at("edges").begin(); edge != doc.body.at("edges").end(); ++edge)
            for (const char* end : {"from","to"}) output.push_back({"/edges/"+edge.key()+"/"+end+"/node","subobject",text(edge.value().at(end).at("node")),"graph.node",doc.id});
        for (auto entry = doc.body.at("entries").begin(); entry != doc.body.at("entries").end(); ++entry)
            if (!entry.value().is_null()) output.push_back({"/entries/"+pointer_token(entry.key()),"subobject",text(entry.value()),"graph.node",doc.id});
    }
    return output;
}
std::vector<std::string> model_field_path(const Document& doc, const std::string& path, bool remove) {
    if(animation_model::supports(doc))return animation_model::field_path(doc,path,remove);
    if(export_config(doc)) {
        const auto& keys=export_rules().at("atomicSets");
        require(!remove && path.starts_with("/") && std::find(keys.begin(),keys.end(),path.substr(1))!=keys.end(),"INVALID_PATH");
        return {path.substr(1)};
    }
    if(motion_model::supports(doc))return motion_model::field_path(doc,path,remove);
    if(map_model::supports(doc))return map_model::field_path(doc,path,remove);
    require(!path.empty() && path.front() == '/', "INVALID_PATH");
    const bool graph2 = doc.kind == "graph" && doc.schema == 2;
    if (!graph2) require(!path.ends_with('/') && path.find('~') == std::string::npos, "INVALID_PATH");
    const auto* schema = descriptor(doc);
    require(schema, "UNSUPPORTED_SCHEMA");
    const Json* current = &schema->at("properties").at("body");
    std::vector<std::string> parts;
    // 引用索引返回标准 JSON Pointer。用同一套规则还原任意入口标签，包括空标签。
    try {
        Json::json_pointer pointer(path);
        while (!pointer.empty()) {
            parts.push_back(pointer.back());
            pointer.pop_back();
        }
    } catch (const Json::parse_error&) {
        throw Error("INVALID_PATH");
    }
    std::reverse(parts.begin(), parts.end());
    // 播放器子字段只允许冻结注册中的相对路径。
    if(doc.kind=="scene" && doc.schema==2 && parts.size()>4 && parts[0]=="entities" && parts[2]=="components" &&
       doc.body.contains("entities") && doc.body.at("entities").contains(parts[1])) {
        const auto& entity=doc.body.at("entities").at(parts[1]);
        if(entity.contains("components") && entity.at("components").contains(parts[3]) &&
           entity.at("components").at(parts[3]).value("type","")=="animation.player") {
            std::string relative;
            for(std::size_t i=4;i<parts.size();++i)relative+="/"+parts[i];
            const auto& paths=animation_registry::registration().at("component").at("mutableRelativePaths");
            require(!remove && std::find(paths.begin(),paths.end(),relative)!=paths.end(),"INVALID_PATH");
            return parts;
        }
    }
    for (const auto& part : parts) {
        if (!graph2) require(!part.empty() && part != "extensions", "INVALID_PATH");
        current = &resolve(*current,schema_root(doc));
        // 数组只整体替换；联合值和引用也作为原子值替换，避免一半类型一半数据。
        require(!current->contains("anyOf") && !current->contains("oneOf") && current->value("type", "") != "array", "INVALID_PATH");
        if (current->contains("properties") && current->at("properties").contains(part)) {
            require(part != "extensions", "INVALID_PATH");
            current = &current->at("properties").at(part);
        } else {
            require(current->contains("additionalProperties") && current->at("additionalProperties").is_object(), "INVALID_PATH");
            if (current->contains("propertyNames")) schema_check(Json(part), current->at("propertyNames"));
            current = &current->at("additionalProperties");
        }
    }
    require(!parts.empty(), "INVALID_PATH");
    return parts;
}
namespace {
void mutable_paths(const Json& input,const Json& root,const std::string& prefix,Json& result) {
    const auto& schema=resolve(input,root);
    if(!prefix.empty())result.push_back(prefix);
    if(schema.contains("oneOf") || schema.contains("anyOf") || schema.value("type","")=="array")return;
    if(schema.contains("properties"))for(auto item=schema.at("properties").begin();item!=schema.at("properties").end();++item)
        if(item.key()!="extensions")mutable_paths(item.value(),root,prefix+"/"+item.key(),result);
    if(schema.contains("additionalProperties") && schema.at("additionalProperties").is_object())
        mutable_paths(schema.at("additionalProperties"),root,prefix+"/<id>",result);
}
}
Json describe_model(const std::string& kind,int version) {
    if(kind=="motion.space" && version==1)return motion_registry::describe();
    if(kind=="scene3d.fps_rules" && version==1 && scene3d_model::available())return fps_rules::describe();
    if(kind=="scene3d.fps_rules" && version==2 && scene3d_model::available())return fps_rules::describe_v2();
    if(kind=="scene3d.fps_rules" && version==3 && scene3d_model::available())return fps_rules::describe_v3();
    if(kind=="scene3d.fps_rules" && version==4 && scene3d_model::available())return fps_rules::describe_v4();
    if(kind=="scene3d.fps_rules" && version==5 && scene3d_model::available())return fps_rules::describe_v5();
    if(kind=="scene3d" && version==1)return scene3d_model::describe();
    if(kind=="asset.metadata" && version==1)return {{"kind",kind},{"schemaVersion",1},{"namespace","asset_metadata"},
        {"schemaJson",asset_metadata_schema()},{"schemaHash",hash(asset_metadata_schema().dump())},
        {"registeredImportProfiles",import_profiles().at("profiles")},{"processorAvailable",false},
        {"semanticRuleIds",{"asset.provenance.1",path_key_version}},{"referenceRules",Json::array()},
        {"limits",{{"bytes",262144}}}};
    // 目录请求只有 kind 和版本。动画处理器要求对象正文，不能让空的类型探针
    // 落到普通文档分支，导致整个目录（包括地图）无法读取。真实文档仍走完整校验。
    if(kind=="animation.clip" && version==1) {
        require(animation_model::available(),"UNSUPPORTED_SCHEMA");
        auto result=animation_model::describe();
        const auto& clip=animation_clip_schema();
        const auto& registration=animation_registry::registration();
        const auto& paths=registration.at("document").at("mutablePaths");
        Json refs=Json::array();
        for(const auto& ref:registration.at("references"))
            if(ref.at("from")=="animation.clip@1")refs.push_back(ref);
        result.update({{"schemaJson",clip},{"schemaHash",hash(clip.dump())},{"mutablePaths",paths},
                       {"mutationPaths",{{"set_field",paths},{"remove_field",Json::array()}}},
                       {"componentTypes",Json::array()},{"runtimeProfiles",Json::array()},{"writerProfiles",Json::array()},
                       {"referenceRules",refs},{"limits",{{"bytes",1048576},{"operations",64}}}});
        return result;
    }
    Document document;document.kind=kind;document.schema=version;
    const auto* schema=descriptor(document);require(schema,"UNSUPPORTED_SCHEMA");
    const auto& root=schema_root(document);
    Json concrete=*schema;
    if(root.contains("$defs"))concrete["$defs"]=root.at("$defs");
    if(export_config(document)){
        const auto& rule=export_rules();
        Json paths=Json::array();
        for(const auto& key:rule.at("atomicSets"))paths.push_back("/"+text(key));
        Json refs=Json::array();
        for(const auto& [field,ref]:rule.at("referenceFields").items())
            refs.push_back({{"path","/"+field},{"kind",ref.at(0)},{"type",ref.at(1)},{"scopeDocumentId",ref.at(2)}});
        return {{"kind",kind},{"schemaVersion",version},{"namespace","document"},{"status","implemented"},
            {"schemaJson",concrete},{"schemaHash",hash(concrete.dump())},{"mutablePaths",paths},
            {"mutationPaths",{{"set_field",paths},{"remove_field",rule.at("removals")}}},
            {"referenceRules",refs},{"componentTypes",Json::array()},
            {"runtimeProfiles",Json::array()},{"writerProfiles",Json::array()},
            {"semanticRuleIds",{"core-model.public-offline.1"}},{"limits",{{"bytes",1048576},{"operations",64}}}};
    }
    if(map_model::supports(document)) {
        const auto& rules=map_registration().at("documentKinds");
        const auto rule=std::find_if(rules.begin(),rules.end(),[&](const auto& entry){
            return entry.at("kind")==kind && entry.at("schemaVersion")==version;
        });
        require(rule!=rules.end(),"UNSUPPORTED_SCHEMA");
        const auto& paths=rule->at("mutationPaths");
        // 新分支精确披露冻结的写路径和引用角色，运行及导出能力仍由各自入口登记。
        return {{"kind",kind},{"schemaVersion",version},{"namespace","document"},{"status","implemented"},
            {"schemaJson",concrete},{"schemaHash",hash(concrete.dump())},
            {"mutablePaths",paths.at("set_field")},{"mutationPaths",paths},{"componentTypes",Json::array()},
            {"runtimeProfiles",Json::array()},{"writerProfiles",Json::array()},
            {"semanticRuleIds",{"core-model.text-map.1"}},{"referenceRules",rule->at("logicalReferences")},
            {"limits",{{"bytes",1048576},{"operations",64}}}};
    }
    Json paths=Json::array();mutable_paths(schema->at("properties").at("body"),root,"",paths);
    Json components=Json::array();
    if(kind=="scene" || kind=="prefab")for(const auto& branch:root.at("$defs").at("component").at("oneOf")) {
        const auto& component=resolve(branch,root);
        components.push_back({{"type",component.at("properties").at("type").at("const")},
            {"schemaVersion",component.at("properties").at("schemaVersion").at("const")}});
    }
    // 这里只声明作者Schema处理器。空目标集合明确表示尚未接通运行/Writer能力。
    return {{"kind",kind},{"schemaVersion",version},{"namespace","document"},{"status","implemented"},
        {"schemaJson",concrete},{"schemaHash",hash(concrete.dump())},{"mutablePaths",paths},{"componentTypes",components},
        {"runtimeProfiles",Json::array()},{"writerProfiles",Json::array()},
        {"semanticRuleIds",{(kind=="graph" && version==2) || component_container(document) ?
            "core-model.graph2-st01.1":"core-model.1",path_key_version}},{"referenceRules","typed-and-registered-fields-v1"},
        {"limits",{{"bytes",1048576},{"operations",64},{"entities",10000},{"componentsPerEntity",64}}}};
}
Json list_models(const Json& params) {
    const auto registry=active_author_registry();
    const auto& catalog=registry_hash(registry);std::string after;
    if(!params.at("after").is_null()) {
        const auto cursor=parse(text(params.at("after")),2048);
        require(cursor.is_object() && cursor.size()==2 && cursor.value("catalogHash","")==catalog && cursor.contains("key"),"CURSOR_EXPIRED");
        after=text(cursor.at("key"));
    }
    std::map<std::string,Json> entries;
    if(motion_registry::bound_hash()) {
        auto item=motion_registry::describe();
        item.erase("schemaJson");
        entries.emplace("motion.space@1",std::move(item));
    }
    auto graph2=describe_model("graph",2);graph2.erase("schemaJson");entries.emplace("graph@2",std::move(graph2));
    if(scene3d_model::available()) {
        auto scene3d=describe_model("scene3d",1);scene3d.erase("schemaJson");
        entries.emplace("scene3d@1",std::move(scene3d));
        // 主目录仍保持原身份；各代 3D 子表各自声明父注册与自身摘要。
        auto rules1=fps_rules::describe(); rules1.erase("schemaJson");
        rules1["registryHash"]=fps_rules::identity();
        rules1["baseRegistryHash"]=*scene3d_model::bound_registry_hash();
        entries.emplace("scene3d.fps_rules@1",std::move(rules1));
        auto rules2=fps_rules::describe_v2(); rules2.erase("schemaJson");
        rules2["registryHash"]=fps_rules::identity_v2();
        rules2["baseRegistryHash"]=*scene3d_model::bound_registry_hash();
        entries.emplace("scene3d.fps_rules@2",std::move(rules2));
        auto rules3=fps_rules::describe_v3(); rules3.erase("schemaJson");
        rules3["registryHash"]=fps_rules::identity_v3();
        rules3["baseRegistryHash"]=*scene3d_model::bound_registry_hash();
        entries.emplace("scene3d.fps_rules@3",std::move(rules3));
        auto rules4=fps_rules::describe_v4(); rules4.erase("schemaJson");
        rules4["registryHash"]=fps_rules::identity_v4();
        rules4["baseRegistryHash"]=*scene3d_model::bound_registry_hash();
        entries.emplace("scene3d.fps_rules@4",std::move(rules4));
        auto rules5=fps_rules::describe_v5(); rules5.erase("schemaJson");
        rules5["registryHash"]=fps_rules::identity_v5();
        rules5["baseRegistryHash"]=*scene3d_model::bound_registry_hash();
        entries.emplace("scene3d.fps_rules@5",std::move(rules5));
    }
    if(includes_animation(registry)) {
        auto clip=describe_model("animation.clip",1);clip.erase("schemaJson");
        entries.emplace("animation.clip@1",std::move(clip));
    }
    for(const auto& schema:model_schema().at("oneOf")) {
        const auto kind=text(schema.at("properties").at("kind").at("const"));
        const auto version=schema.at("properties").at("schemaVersion").at("const").get<int>();
        auto item=describe_model(kind,version);item.erase("schemaJson");
        entries.emplace(kind+"@"+std::to_string(version),std::move(item));
    }
    if(registry==ModelRegistry::public_offline || includes_animation(registry)){
        auto config=describe_model("project.export",2);config.erase("schemaJson");entries.emplace("project.export@2",std::move(config));
    }
    if(includes_maps(registry))
        for(const auto& rule:map_registration().at("documentKinds")) {
            const auto kind=text(rule.at("kind"));
            const auto version=rule.at("schemaVersion").get<int>();
            auto item=describe_model(kind,version);item.erase("schemaJson");
            entries.emplace(kind+"@"+std::to_string(version),std::move(item));
        }
    require(after.empty() || entries.contains(after),"CURSOR_EXPIRED");
    Json items=Json::array();std::string last;bool more=false;
    for(const auto& [key,item]:entries)if(key>after) {
        if(items.size()==params.at("limit").get<std::size_t>()){more=true;break;}
        items.push_back(item);last=key;
    }
    return {{"schemaCatalogHash",catalog},{"items",items},{"nextAfter",more?Json(Json{{"catalogHash",catalog},{"key",last}}.dump()):Json(nullptr)}};
}
}
