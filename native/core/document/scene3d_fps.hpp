#pragma once
#include "core/document/scene3d_model.hpp"
#include <set>

// 规则单独注册。没有规则的场景继续使用历史 scene3d 注册和原有快照摘要。
namespace gg::fps_rules {
inline bool supports(const Document& d) {
    return d.kind=="scene3d.fps_rules" && (d.schema==1 || d.schema==2 || d.schema==3 || d.schema==4) && d.body.is_object();
}
inline const Json& schema() {
    static const Json value=parse(R"json({
      "type":"object","additionalProperties":false,"required":["kind","schemaVersion","body"],
      "properties":{"kind":{"const":"scene3d.fps_rules"},"schemaVersion":{"const":1},
        "body":{"type":"object","additionalProperties":false,
          "required":["sceneDocumentId","playerObjectId","targetObjectIds","goal","yawCdeg"],
          "properties":{"sceneDocumentId":{"$ref":"#/$defs/Uuid"},"playerObjectId":{"$ref":"#/$defs/Uuid"},
            "targetObjectIds":{"type":"array","minItems":2,"maxItems":12,"uniqueItems":true,"items":{"$ref":"#/$defs/Uuid"}},
            "goal":{"const":"hit_all_targets"},"yawCdeg":{"type":"integer","minimum":-18000,"maximum":17999}}}},
      "$defs":{"Uuid":{"type":"string","pattern":"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"}}
    })json");
    return value;
}
inline Json describe() {
    return {{"kind","scene3d.fps_rules"},{"schemaVersion",1},{"namespace","document"},{"status","implemented"},
        {"schemaJson",schema()},{"schemaHash",hash(schema().dump())},{"mutablePaths",Json::array()},
        {"mutationPaths",{{"set_field",Json::array()},{"remove_field",Json::array()}}},
        {"referenceRules",Json::array({"/sceneDocumentId","/playerObjectId","/targetObjectIds/*"})},
        {"componentTypes",Json::array()},{"runtimeProfiles",Json::array()},{"writerProfiles",Json::array()},
        {"fieldUnits",{{"/yawCdeg","centidegree"}}},{"semanticRuleIds",{"core-model.scene3d.fps_rules.1"}},
        {"limits",{{"bytes",4096},{"operations",64},{"targets",12}}}};
}
// v2 使用独立 Schema 和身份；复制 v1 投影，不修改历史冻结字节或语义。
inline const Json& schema_v2() {
    static const Json value=[] {
        Json result=schema();
        result["properties"]["schemaVersion"]["const"]=2;
        auto& body=result["properties"]["body"];
        body["required"].push_back("combat");
        body["properties"]["combat"]=parse(R"json({"type":"object","additionalProperties":false,
          "required":["mode","weapon","recoil","enemy","ballistics","hitReaction"],
          "properties":{"mode":{"enum":["combat","range"]},"weapon":{"enum":["mp5","pulse","rail"]},
          "recoil":{"enum":["standard","strong","light"]},"ballistics":{"const":"projectile"},
          "hitReaction":{"const":"regional"},"enemy":{"type":"object","additionalProperties":false,
          "required":["outfit","goggles","armor"],"properties":{
          "outfit":{"enum":["woodland","desert","urban"]},"goggles":{"enum":["amber","smoke"]},
          "armor":{"enum":["olive","sand","black"]}}}}})json");
        return result;
    }();
    return value;
}
inline Json describe_v2() {
    auto result=describe();
    result["schemaVersion"]=2;
    result["schemaJson"]=schema_v2();
    result["schemaHash"]=hash(schema_v2().dump());
    result["semanticRuleIds"]=Json::array({"core-model.scene3d.fps_rules.2"});
    return result;
}
// 双爆点局使用独立的规则代次。坐标是地面上的 [x,z] 米值；列表顺序区分 A、B。
inline const Json& schema_v3() {
    static const Json value=[] {
        Json result=schema_v2();
        result["properties"]["schemaVersion"]["const"]=3;
        auto& body=result["properties"]["body"];
        body["required"].push_back("objective");
        auto& fields=body["properties"];
        fields["goal"]["const"]="defuse";
        fields["combat"]["properties"]["mode"]=Json{{"const","combat"}};
        fields["targetObjectIds"]["maxItems"]=6;
        fields["objective"]=parse(R"json({"type":"object","additionalProperties":false,
          "required":["sites","fuseSeconds","plan","theme","roundsToWin"],
          "properties":{
            "sites":{"type":"array","minItems":2,"maxItems":2,"items":{
              "type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":-23,"maximum":23}}},
            "fuseSeconds":{"type":"integer","minimum":20,"maximum":60},
            "plan":{"enum":["split","rush","flank"]},"theme":{"enum":["sandstone","harbor"]},
            "roundsToWin":{"type":"integer","minimum":1,"maximum":5}}})json");
        return result;
    }();
    return value;
}
inline Json describe_v3() {
    auto result=describe_v2();
    result["schemaVersion"]=3;
    result["schemaJson"]=schema_v3();
    result["schemaHash"]=hash(schema_v3().dump());
    result["semanticRuleIds"]=Json::array({"core-model.scene3d.fps_rules.3"});
    result["fieldUnits"]["/objective/sites/*/*"]="meter";
    result["fieldUnits"]["/objective/fuseSeconds"]="second";
    result["limits"]["targets"]=6;
    result["limits"]["minSiteDistanceM"]=6;
    return result;
}
inline const std::string& identity() {
    const auto& base=scene3d_model::bound_registry_hash();
    require(base.has_value(),"UNSUPPORTED_SCHEMA");
    static const auto value=hash(Json{{"baseRegistryHash",*base},{"document",describe()}}.dump());
    return value;
}
inline const std::string& identity_v2() {
    const auto& base=scene3d_model::bound_registry_hash();
    require(base.has_value(),"UNSUPPORTED_SCHEMA");
    static const auto value=hash(Json{{"baseRegistryHash",*base},{"document",describe_v2()}}.dump());
    return value;
}
inline const std::string& identity_v3() {
    const auto& base=scene3d_model::bound_registry_hash();
    require(base.has_value(),"UNSUPPORTED_SCHEMA");
    static const auto value=hash(Json{{"baseRegistryHash",*base},{"document",describe_v3()}}.dump());
    return value;
}
// 第四代仅扩展歼灭战的战斗配置。独立登记并保留旧场景、目标引用和所有旧快照身份。
inline const Json& schema_v4() {
    static const Json value=[] {
        Json result=schema_v2();
        result["properties"]["schemaVersion"]["const"]=4;
        auto& combat=result["properties"]["body"]["properties"]["combat"];
        auto& props=combat["properties"];
        props["mode"]=Json{{"const","combat"}};
        props["weapon"]["enum"].push_back("ak47");
        props["enemy"]["properties"]["outfit"]["enum"].push_back("human_urban");
        props["enemy"]["properties"]["outfit"]["enum"].push_back("human_desert");
        props["enemy"]["properties"]["outfit"]["enum"].push_back("human_woodland");
        for(auto field:{"squad","shotAudio","playerGrenades","enemyGrenades","ak47"}) {
            combat["required"].push_back(field);
            props[field]=Json{{"type","boolean"}};
        }
        combat["required"].push_back("enemyWeapons");
        props["enemyWeapons"]=Json{{"type","array"},{"minItems",2},{"maxItems",12},{"items",props["weapon"]}};
        return result;
    }();
    return value;
}
inline Json describe_v4() {
    auto result=describe_v2();
    result["schemaVersion"]=4;
    result["schemaJson"]=schema_v4();
    result["schemaHash"]=hash(schema_v4().dump());
    result["semanticRuleIds"]=Json::array({"core-model.scene3d.fps_rules.4"});
    return result;
}
inline const std::string& identity_v4() {
    const auto& base=scene3d_model::bound_registry_hash();
    require(base.has_value(),"UNSUPPORTED_SCHEMA");
    static const auto value=hash(Json{{"baseRegistryHash",*base},{"document",describe_v4()}}.dump());
    return value;
}
inline void validate(const Document& d) {
    require(supports(d) && uuid(d.id) && d.body.dump().size()<=4096,"UNSUPPORTED_SCHEMA");
    schema_check(Json{{"kind",d.kind},{"schemaVersion",d.schema},{"body",d.body}},d.schema==4?schema_v4():d.schema==3?schema_v3():d.schema==2?schema_v2():schema());
    require(d.body.at("yawCdeg").is_number_integer(),"TYPE_MISMATCH");
    if(d.schema==4) {
        const auto& c=d.body.at("combat");
        require(c.at("enemyWeapons").size()==d.body.at("targetObjectIds").size(),"INVALID_REFERENCE");
        require(c.at("weapon")!="ak47" || c.at("ak47")==true,"INVALID_MESSAGE");
    }
    if(d.schema==3) {
        const auto& objective=d.body.at("objective");
        require(objective.at("fuseSeconds").is_number_integer() && objective.at("roundsToWin").is_number_integer(),"TYPE_MISMATCH");
        // JSON Schema 约束单轴，点间距离另行校验，恰好 6 米合法。
        const auto& sites=objective.at("sites");
        const double dx=sites[0][0].get<double>()-sites[1][0].get<double>();
        const double dz=sites[0][1].get<double>()-sites[1][1].get<double>();
        require(dx*dx+dz*dz>=36.0,"INVALID_MESSAGE");
    }
}
inline std::vector<Reference> references(const Document& d) {
    validate(d);
    const auto scene=text(d.body.at("sceneDocumentId"));
    std::vector<Reference> refs={{"/sceneDocumentId","document",scene,"scene3d",""},
        {"/playerObjectId","subobject",text(d.body.at("playerObjectId")),"scene3d.object",scene}};
    unsigned i=0;
    for(const auto& id:d.body.at("targetObjectIds"))
        refs.push_back({"/targetObjectIds/"+std::to_string(i++),"subobject",text(id),"scene3d.object",scene});
    return refs;
}
// 通用引用检查保证 UUID、文档类型和归属，此处再核对角色和靶体的具体组件。
inline void validate_links(const State& state) {
    std::set<std::string> scenes;
    for(const auto& [id,rules]:state.documents) if(supports(rules)) {
        const auto& body=rules.body;
        const auto scene=text(body.at("sceneDocumentId"));
        require(scenes.insert(scene).second && state.documents.contains(scene),"INVALID_REFERENCE");
        const auto& source=state.documents.at(scene);
        require(scene3d_model::supports(source),"INVALID_REFERENCE");
        std::set<std::string> targets;
        for(const auto& target:body.at("targetObjectIds"))require(targets.insert(text(target)).second,"INVALID_REFERENCE");
        unsigned players=0;
        for(const auto& object:source.body.at("objects")) {
            if(object.at("kind")=="character") {
                require(object.at("id")==body.at("playerObjectId"),"INVALID_REFERENCE");
                ++players;
            }
            if(targets.erase(text(object.at("id"))))
                require(object.at("kind")=="static" && object.at("collider").at("shape")=="box","INVALID_REFERENCE");
        }
        require(players==1 && targets.empty(),"INVALID_REFERENCE");
    }
}
}
