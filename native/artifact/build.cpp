// 首路径能力逐项链接；未实现的启用组件必须阻断，不能裁掉后声称可运行。
#include "artifact/build.hpp"
#include "core/document/model_v2.hpp"
#include "engine/catalog.hpp"
#include "engine/graph.hpp"
#include "engine/runner.hpp"
#include <numbers>
namespace gg::artifact {
namespace {
void diagnostic(Json& list,const std::string& code,const std::string& document,const std::string& path) {
    require(list.size()<4096,"LIMIT_EXCEEDED");list.push_back({{"code",code},{"severity","error"},{"documentId",document},
        {"path",path.empty()?Json(nullptr):Json(path)},{"sourceIds",Json::array()},{"messageKey","artifact."+code},{"args",Json::object()}});
}
const Document& select_document(const State& state,const std::string& id,const std::string& kind,int schema) {
    require(state.documents.contains(id),"SNAPSHOT_REFERENCE_MISSING");const auto& doc=state.documents.at(id);
    require(doc.kind==kind && doc.schema==schema,"UNSUPPORTED_SCHEMA");return doc;
}
std::map<std::string,std::string> actions_for(const State& state,const Json& entity) {
    std::map<std::string,std::string> actions;
    for(const auto& component:entity.at("components"))if(component.at("type")=="input.controller") {
        const auto& doc=select_document(state,text(component.at("data").at("map").at("id")),"input.map",1);
        for(auto item=doc.body.at("actions").begin();item!=doc.body.at("actions").end();++item)actions.emplace(item.key(),text(item.value().at("valueType")));
    }
    return actions;
}
BuildPlan prepare_graph1(SnapshotReadPort& source,const std::string& settings_id,const Json& options,const std::function<void()>& checkpoint,ModelRegistry registry) {
    checkpoint();const auto& state=source.state();
    require(options.at("catalogHash")==contracts::graph_nodes_hash(),"CATALOG_MISMATCH");
    require(options.at("compilerBuild")==compiler_build,"COMPILER_BUILD_MISMATCH");
    require((options.at("runtimeProfileId")=="gg-wasm32-scalar-js-eh-1" || options.at("runtimeProfileId")=="gg-wasm32-scalar-js-eh-2" ||
        options.at("runtimeProfileId")=="gg-wasm32-scalar-js-eh-2a") &&
        content_hash(text(options.at("runtimeProfileHash"))),"RUNTIME_PROFILE_UNSUPPORTED");
    const auto& settings=select_document(state,settings_id,"project.settings",2);
    const auto& scene=select_document(state,text(options.at("entrySceneId")),"scene",2);
    BuildPlan result;result.id=random_uuid();result.options=options;
    try{validate_state(state,settings_id,registry);}catch(const Error& error){diagnostic(result.diagnostics,error.code,scene.id,"");}
    if(!settings.body.at("entryGraphs").empty())diagnostic(result.diagnostics,"CAPABILITY_NOT_IMPLEMENTED",settings.id,"/entryGraphs");
    std::size_t main=0;
    for(auto entity=scene.body.at("entities").begin();entity!=scene.body.at("entities").end();++entity) {
        checkpoint();const auto base="/entities/"+entity.key()+"/components/";
        for(auto component=entity.value().at("components").begin();component!=entity.value().at("components").end();++component) {
            const auto& value=component.value();const auto type=text(value.at("type"));if(!value.at("enabled").get<bool>() && type!="input.controller")continue;
            const auto path=base+component.key();
            if(type=="camera2d" && value.at("enabled").get<bool>() && value.at("data").at("main").get<bool>())++main;
            if(type=="sprite2d" || type=="audio.source" || type=="physics.collider2d" ||
                (type=="physics.body2d" && value.at("data").at("mode")=="dynamic")) {
                diagnostic(result.diagnostics,"CAPABILITY_NOT_IMPLEMENTED",scene.id,path);continue;
            }
            if(type=="graph.behavior") {
                try {
                    const auto& graph=select_document(state,text(value.at("data").at("graph").at("id")),"graph",1);
                    (void)compiler::analyze_graph({graph.id,graph.version,graph.schema,graph.body},true);
                    const auto actions=actions_for(state,entity.value());
                    for(const auto& node:graph.body.at("nodes")) {
                        const auto node_type=text(node.at("type"));
                        if(node_type=="audio.play")throw Error("CAPABILITY_NOT_IMPLEMENTED");
                        if(node_type=="input.read" || node_type=="event.input") {
                            const auto action=text(node.at("parameters").at("action").at("value"));
                            require(actions.contains(action) && actions.at(action)=="vec2","INPUT_CONTEXT_MISSING");
                        }
                    }
                }catch(const Error& error){diagnostic(result.diagnostics,error.code,scene.id,path);}
            }
        }
    }
    if(main!=1)diagnostic(result.diagnostics,main==0?"CAMERA_MAIN_MISSING":"CAMERA_MAIN_AMBIGUOUS",scene.id,"/entities");
    result.hash=hash(Json{{"planVersion",1},{"planId",result.id},{"snapshot",source.reference()},{"options",options},{"diagnostics",result.diagnostics}}.dump());
    return result;
}
}
BuildPlan prepare(SnapshotReadPort& source,const std::string& settings_id,const Json& options,const std::function<void()>& checkpoint) {
    require(source.reference().at("schemaCatalogHash")==model_catalog_hash(),"SNAPSHOT_CATALOG_UNSUPPORTED");
    return prepare_graph1(source,settings_id,options,checkpoint,ModelRegistry::legacy);
}
BuildPlan prepare_h5(SnapshotReadPort& source,const std::string& settings_id,const Json& options,const std::function<void()>& checkpoint) {
    // 只有已验证的固定 D/E 读者及 game_export consumer 可进入此内部编译路由。
    checkpoint();
    require(source.purpose()=="game_export","SNAPSHOT_CONSUMER_INVALID");
    auto registry=registry_from_hash(text(source.reference().at("schemaCatalogHash")));
    require(registry==ModelRegistry::public_offline || registry==ModelRegistry::project_export,"SNAPSHOT_CATALOG_UNSUPPORTED");
    require(options.is_object() && options.size()==6 && options.value("targetProfileId",Json(nullptr))=="h5-v1" &&
        options.value("targetRulesetHash",Json(nullptr))=="sha256:3fa6272466d4624013a8f24cb57f9ebd815a5ecddd379bd8a624e1c6282f81f5" &&
        options.value("buildType",Json(nullptr))=="debug" && options.contains("includeSourceMaps") && options.at("includeSourceMaps")==false &&
        options.contains("signingCredentialRef") && options.at("signingCredentialRef").is_null() &&
        options.contains("exportConfigDocumentId") && options.at("exportConfigDocumentId").is_string() &&
        uuid(text(options.at("exportConfigDocumentId"))),"TARGET_PROFILE_UNSUPPORTED");
    const auto& state=source.state();
    const auto& config=select_document(state,text(options.at("exportConfigDocumentId")),"project.export",2);
    require(config.body.at("target")=="h5" && config.body.at("profileId")=="h5-v1","EXPORT_CONFIG_MISMATCH");
    const auto& scene=select_document(state,text(config.body.at("entryScene").at("id")),"scene",2);
    Json lowering={{"entrySceneId",scene.id},{"compilerBuild",compiler_build},{"catalogHash",contracts::graph_nodes_hash()},
        {"runtimeProfileId","gg-wasm32-scalar-js-eh-2a"},{"runtimeProfileHash","sha256:4278b4dffdeeef7f3065478b080386563d0da5392fa09d55f9f9da1f40a14f16"}};
    auto plan=prepare_graph1(source,settings_id,lowering,checkpoint,*registry);
    std::map<std::string,std::set<std::string>> roles;
    roles[settings_id].insert("settings");roles[config.id].insert("export_config");roles[scene.id].insert("entry_scene");
    std::set<std::string> inactive;
    for(const auto& [entity_id,entity]:scene.body.at("entities").items()) {
        for(const auto& [id,component]:entity.at("components").items()) {
            const auto path="/entities/"+entity_id+"/components/"+id;
            const auto type=text(component.at("type"));
            if(!component.at("enabled").get<bool>() && type!="input.controller"){inactive.insert(path);continue;}
            if(type=="input.controller")roles[text(component.at("data").at("map").at("id"))].insert("input_map");
            else if(type=="graph.behavior" && component.at("schemaVersion")==1)roles[text(component.at("data").at("graph").at("id"))].insert("behavior_graph");
            else if(type!="camera2d")diagnostic(plan.diagnostics,"H5_COMPONENT_UNSUPPORTED",scene.id,path);
        }
    }
    Json documents=Json::array();
    for(const auto& [id,document_roles]:roles) {
        checkpoint();const auto& doc=state.documents.at(id);
        // 固定原字节再次逐项读回；路径过滤仅适用于不会参与运行的组件。
        (void)source.document_bytes(id);
        documents.push_back({{"documentId",id},{"kind",doc.kind},{"schemaVersion",doc.schema},{"versionId",doc.version},{"contentHash",doc.content_hash},{"roles",document_roles}});
        if(document_roles.contains("input_map")) {
            for(const auto& [action_id,action]:doc.body.at("actions").items()) {
                const auto& bindings=action.at("bindings");
                for(std::size_t i=0;i<bindings.size();++i)if(bindings.at(i).at("device")!="keyboard")
                    diagnostic(plan.diagnostics,"H5_INPUT_DEVICE_UNSUPPORTED",id,"/actions/"+action_id+"/bindings/"+std::to_string(i));
            }
        }
        for(const auto& ref:references(doc)) {
            if(id==scene.id) {
                const auto start=ref.path.find("/components/");
                if(start!=std::string::npos && inactive.contains(ref.path.substr(0,ref.path.find('/',start+12))))continue;
            }
            // 默认场景是设置元数据；本次游戏的入口由选择的导出配置确定。
            if(id==settings_id && ref.path=="/defaultSceneId")continue;
            const bool supported=ref.kind=="document"?roles.contains(ref.target):
                (ref.kind=="entity" || ref.kind=="subobject") && roles.contains(ref.scope_document);
            if(!supported)diagnostic(plan.diagnostics,"H5_REFERENCE_UNSUPPORTED",id,ref.path);
        }
    }
    plan.h5_closure={{"format","gg-h5-fixed-source/1"},{"snapshot",source.reference()},{"settingsId",settings_id},
        {"exportConfigDocumentId",config.id},{"entrySceneId",scene.id},{"documents",documents},{"assets",Json::array()}};
    plan.hash=hash(Json{{"planVersion",1},{"route","gg-h5-graph1-source-2a.dev.1"},{"planId",plan.id},{"snapshot",source.reference()},
        {"options",options},{"lowering",lowering},{"sourceClosureHash",hash(plan.h5_closure.dump())},{"diagnostics",plan.diagnostics}}.dump());
    return plan;
}
BundleOutput compile(SnapshotReadPort& source,const std::string& settings_id,const BuildPlan& plan,const std::function<void()>& checkpoint) {
    require(plan.diagnostics.empty(),"PLAN_HAS_ERRORS");checkpoint();const auto& state=source.state();
    const auto& settings=select_document(state,settings_id,"project.settings",2);
    const auto& scene=select_document(state,text(plan.options.at("entrySceneId")),"scene",2);
    BundleOutput output;auto& manifest=output.manifest;
    manifest={{"bundleFormat","gg-runtime-bundle-1"},{"capabilitySet","scene2-graph1-first-path-1"},{"unitsVersion","gg-plane-down-radian-runtime-1"},
        {"compilerBuild",compiler_build},{"catalogHash",contracts::graph_nodes_hash()},{"schemaCatalogHash",source.reference().at("schemaCatalogHash")},
        {"runtimeProfileId",plan.options.at("runtimeProfileId")},{"runtimeProfileHash",plan.options.at("runtimeProfileHash")},
        {"fixedStepHz",settings.body.at("fixedStepHz")},{"entrySceneId",scene.id},{"inputMaps",Json::object()},
        {"graphs",Json::array()},{"assets",Json::array()},{"blocks",Json::array()},
        {"scene",{{"documentId",scene.id},{"planes",scene.body.at("planes")},{"entities",Json::object()},{"activeCamera",nullptr}}}};
    std::map<std::string,compiler::CompiledGraph> compiled;
    std::uint32_t ordinal=0;std::size_t block_bytes=0;
    for(auto entity=scene.body.at("entities").begin();entity!=scene.body.at("entities").end();++entity) {
        checkpoint();const auto& value=entity.value();auto transform=value.at("transform");
        transform["rotationRadians"]=transform.at("rotation").get<double>()*(std::numbers::pi/180.0);transform.erase("rotation");
        Json runtime_entity={{"parentId",value.at("parentId")},{"scheduleOrdinal",ordinal++},{"transform",transform},
            {"spatial",value.at("spatial")},{"components",Json::object()}};
        std::string controller;
        for(auto component=value.at("components").begin();component!=value.at("components").end();++component)if(component.value().at("type")=="input.controller") {
            controller=component.key();const auto map_id=text(component.value().at("data").at("map").at("id"));
            const auto& map=select_document(state,map_id,"input.map",1);manifest["inputMaps"][map_id]={{"actions",map.body.at("actions")}};
        }
        for(auto component=value.at("components").begin();component!=value.at("components").end();++component) {
            const auto& author=component.value();const auto type=text(author.at("type"));
            // 禁用且无运行时激活API的组件不参与运行闭包；作者快照仍完整保留给Writer。
            if(!author.at("enabled").get<bool>() && type!="input.controller")continue;
            auto target=author;
            if(type=="camera2d" && author.at("data").at("main").get<bool>())manifest["scene"]["activeCamera"]={{"entityId",entity.key()},{"componentId",component.key()}};
            if(type=="graph.behavior") {
                const auto graph_id=text(author.at("data").at("graph").at("id"));const auto& graph=select_document(state,graph_id,"graph",1);
                compiler::CompileOptions options{text(plan.options.at("runtimeProfileId")),compiler_build,settings.body.at("fixedStepHz").get<unsigned>(),actions_for(state,value)};
                // 每个实例均用自身动作上下文编译校验，之后才允许按相同IR内容去重。
                auto program=compiler::compile_graph({graph.id,graph.version,graph.schema,graph.body},options);const auto raw=program.ir.dump();
                if(!output.blocks.contains(program.ir_hash)) {
                    require(raw.size()<=67108864-block_bytes,"BUILD_MEMORY_LIMIT");block_bytes+=raw.size();output.blocks.emplace(program.ir_hash,raw);
                    manifest["blocks"].push_back({{"hash",program.ir_hash},{"bytes",std::to_string(raw.size())},{"mediaType","application/vnd.gamegen.ir+json"},{"purpose","graph_ir"}});
                }
                if(!compiled.contains(graph_id)) {
                    manifest["graphs"].push_back({{"documentId",graph.id},{"sourceVersion",graph.version},{"graphIRHash",program.ir_hash},{"irExecutionHash",program.execution_hash}});
                    compiled.emplace(graph_id,program);
                } else require(compiled.at(graph_id).ir_hash==program.ir_hash,"INPUT_CONTEXT_MISMATCH");
                target["data"]={{"graphId",graph_id},{"graphIRHash",program.ir_hash},{"defaultEntry",author.at("data").at("entry")},
                    {"inputControllerId",controller.empty()?Json(nullptr):Json(controller)},{"initialVariables",author.at("data").at("initialVariables")}};
            }
            runtime_entity["components"][component.key()]=std::move(target);
        }
        manifest["scene"]["entities"][entity.key()]=std::move(runtime_entity);
    }
    checkpoint();schema_check(manifest,contracts::runtime_bundle());
    // 使用真实World装载边界做链接检查，只构造不启动，也不把它记录为运行测试。
    runtime::WorldRunner linked(random_uuid(),manifest,output.blocks,text(plan.options.at("runtimeProfileId")),text(plan.options.at("runtimeProfileHash")));
    require(manifest.dump().size()<=8388608,"LIMIT_EXCEEDED");return output;
}
}
