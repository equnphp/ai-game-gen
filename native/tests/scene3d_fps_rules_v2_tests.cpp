// 使用真实 Core 任务入口检查三代规则的隔离、事务与重开。
#include "core/tasks/core.hpp"
#include "core/document/scene3d_fps.hpp"
#include <chrono>
#include <filesystem>
#include <iostream>
#include <stdexcept>
#include <thread>

using namespace gg;
using namespace std::chrono_literals;

namespace {
void check(bool value,const char* message) { if(!value)throw std::runtime_error(message); }
struct Harness {
    Core core;
    explicit Harness(const std::string& root):core(root) {}
    Json call(const std::string& op,Json params,const std::string& project={},const std::string& revision={}) {
        Json req={{"protocolVersion","1.1"},{"requestId",random_uuid()},{"op",op},{"params",std::move(params)}};
        if(!project.empty())req["projectId"]=project;
        if(!revision.empty())req["expectedRevision"]=revision;
        auto task=std::make_shared<Task>();task->input=req.dump();task->reservation=3145728;core.enqueue(task);
        for(unsigned n=0;n<2000;++n) {
            const auto state=core.poll(task);
            if(state.at("state")=="SUCCEEDED" || state.at("state")=="FAILED" || state.at("state")=="CANCELLED") {
                auto result=parse(task->result);core.release(task);return result;
            }
            std::this_thread::sleep_for(10ms);
        }
        core.cancel(task);core.release(task);throw std::runtime_error("task timeout");
    }
    Json data(const std::string& op,Json params,const std::string& project={},const std::string& revision={}) {
        const auto response=call(op,std::move(params),project,revision);
        if(!response.at("ok").get<bool>())throw std::runtime_error(op+": "+text(response.at("error").at("code")));
        return response.at("data");
    }
};

Json transform() { return {{"translation",{0,0,0}},{"rotation",{0,0,0,1}},{"scale",{1,1,1}}}; }
Json make_body(const std::string& scene,const std::string& player,const std::string& first,const std::string& second) {
    return {{"sceneDocumentId",scene},{"playerObjectId",player},{"targetObjectIds",{first,second}},
        {"goal","hit_all_targets"},{"yawCdeg",0},{"combat",{{"mode","combat"},{"weapon","mp5"},{"recoil","standard"},
            {"enemy",{{"outfit","woodland"},{"goggles","amber"},{"armor","olive"}}},
            {"ballistics","projectile"},{"hitReaction","regional"}}}};
}
bool rejected(const Json& body,int version=2) {
    try { fps_rules::validate(Document{random_uuid(),"","scene3d.fps_rules","",version,body}); return false; }
    catch(const Error&) { return true; }
}
}

int main(int argc,char** argv) {
    if(argc!=2)return 2;
    try {
        const auto old_hash=fps_rules::identity();
        check(old_hash!=fps_rules::identity_v2(),"v1/v2 registry identities must differ");
        check(registry_from_hash(old_hash)==ModelRegistry::fps_rules,"v1 registry lookup");
        check(registry_from_hash(fps_rules::identity_v2())==ModelRegistry::fps_rules_v2,"v2 registry lookup");
        const auto scene=random_uuid(),player=random_uuid(),first=random_uuid(),second=random_uuid(),rules=random_uuid();
        const auto body=make_body(scene,player,first,second);
        check(!rejected(body),"v2 valid body");
        Json changed=body;changed.erase("combat");check(rejected(changed),"v2 combat required");
        check(!rejected(changed,1) && rejected(body,1),"v1 remains closed and unchanged");
        for(const auto& key:{"mode","weapon","recoil","enemy","ballistics","hitReaction"}) {
            changed=body;changed["combat"].erase(key);check(rejected(changed),"missing combat field");
        }
        changed=body;changed["combat"]["extra"]=true;check(rejected(changed),"unknown combat field");
        changed=body;changed["combat"]["enemy"]["extra"]=true;check(rejected(changed),"unknown enemy field");
        changed=body;changed["combat"]["enemy"]["goggles"]="neon";check(rejected(changed),"invalid goggles");
        changed=body;changed["combat"]["weapon"]=true;check(rejected(changed),"wrong weapon type");
        changed=body;changed["combat"]["ballistics"]="instant";check(rejected(changed),"invalid ballistics");

        // v3 必须同时满足完整战斗配置和双爆点目标，旧文档不能隐式升级。
        const auto v2_hash=fps_rules::identity_v2();
        const auto v3_hash=fps_rules::identity_v3();
        check(v3_hash!=old_hash && v3_hash!=v2_hash && registry_from_hash(v3_hash)==ModelRegistry::fps_rules_v3,"v3 registry lookup");
        Json defuse=body;
        defuse["goal"]="defuse";
        defuse["objective"]={{"sites",Json::array({Json::array({-3,0}),Json::array({3,0})})},
            {"fuseSeconds",20},{"plan","split"},{"theme","sandstone"},{"roundsToWin",1}};
        check(!rejected(defuse,3) && rejected(defuse,2) && rejected(defuse,1) && rejected(body,3),"v3 strict identity and minimums");
        changed=defuse;
        changed["objective"]={{"sites",Json::array({Json::array({-23,22.5}),Json::array({23,-23})})},
            {"fuseSeconds",60},{"plan","flank"},{"theme","harbor"},{"roundsToWin",5}};
        for(int n=0;n<4;++n)changed["targetObjectIds"].push_back(random_uuid());
        check(!rejected(changed,3),"v3 upper bounds");
        changed["targetObjectIds"].push_back(random_uuid());check(rejected(changed,3),"v3 too many targets");
        for(const auto& key:{"sites","fuseSeconds","plan","theme","roundsToWin"}) {
            changed=defuse;changed["objective"].erase(key);check(rejected(changed,3),"missing objective field");
        }
        auto invalid=[&](const char* field,const Json& value) {
            changed=defuse;changed["objective"][field]=value;check(rejected(changed,3),field);
        };
        invalid("extra",true);
        invalid("fuseSeconds",19);invalid("fuseSeconds",61);invalid("fuseSeconds",45.0);
        invalid("roundsToWin",0);invalid("roundsToWin",6);invalid("roundsToWin",3.1);
        invalid("plan","other");invalid("theme","forest");
        invalid("sites",Json::array({Json::array({-3,0}),Json::array({2.9999,0})}));
        invalid("sites",Json::array({Json::array({-3,0}),Json::array({3,23.01})}));
        invalid("sites",Json::array({Json::array({-3,0})}));
        invalid("sites",Json::array({Json::array({-3,0}),Json::array({3,0,0})}));
        changed=defuse;changed["combat"]["mode"]="range";check(rejected(changed,3),"v3 combat only");
        changed=defuse;changed["goal"]="hit_all_targets";check(rejected(changed,3),"v3 defuse only");
        changed=defuse;changed["objective"]["plan"]="rush";check(!rejected(changed,3),"v3 rush");
        // 选表必须在进入场景引用检查前明确拒绝混代，避免误把单场景重复引用当成混代错误。
        for(int older:{1,2}) {
            State state;
            state.format=2;
            state.documents[first]=Document{first,"","scene3d.fps_rules","",older,body};
            state.documents[second]=Document{second,"","scene3d.fps_rules","",3,defuse};
            bool denied=false;
            try { minimum_registry(state); }catch(const Error& e) { denied=e.code=="UNSUPPORTED_SCHEMA"; }
            check(denied,"mixed v3 generations");
        }

        const auto path=std::filesystem::absolute(argv[1])/("fps-v2-"+random_uuid());
        std::filesystem::create_directories(path);
        Harness h(path.string());
        const auto project=random_uuid();
        h.data("project.create",{{"directory","Rules.ggproject"},{"name","规则"},{"projectId",project},
            {"defaultSceneId",scene},{"settingsId",random_uuid()},{"authoringMode","3d"}});
        Json objects=Json::array({
            {{"id",player},{"name","角色"},{"kind","character"},{"transform",transform()},{"character",{{"height",1.8},{"radius",0.3}}}},
            {{"id",first},{"name","靶一"},{"kind","static"},{"transform",transform()},{"collider",{{"shape","box"},{"size",{1,1,1}}}}},
            {{"id",second},{"name","靶二"},{"kind","static"},{"transform",transform()},{"collider",{{"shape","box"},{"size",{1,1,1}}}}}
        });
        const Json ops=Json::array({
            {{"kind","set_field"},{"documentId",scene},{"path","/objects"},{"value",objects}},
            {{"kind","create_document"},{"documentId",rules},{"documentKind","scene3d.fps_rules"},{"schemaVersion",2},{"body",body}}
        });
        const auto proposal=h.data("document.propose",{{"operations",ops}},project,"0");
        const auto valid=h.data("document.validate",{{"proposalId",proposal.at("proposalId")},{"proposalHash",proposal.at("proposalHash")}},project,"0");
        const auto commit=h.data("document.commit",{{"proposalId",proposal.at("proposalId")},{"validatedHash",valid.at("validatedHash")}},project,"0");
        check(commit.at("durable")==true && commit.at("revision")=="1","v2 durable commit");
        check(h.data("project.read",Json::object(),project).at("schemaCatalogHash")==fps_rules::identity_v2(),"v2 project registry");
        check(h.data("document.read",{{"documentId",rules}},project).at("body")==body,"v2 read");
        h.data("project.close",Json::object(),project,"1");
        h.data("project.open",{{"directory","Rules.ggproject"},{"mode","read_write"}});
        const auto reopened=h.data("project.read",Json::object(),project);
        check(reopened.at("readOnlyReasons").empty(),"v2 reopened writable");
        check(reopened.at("schemaCatalogHash")==fps_rules::identity_v2(),"v2 reopened registry");
        check(h.data("document.read",{{"documentId",rules}},project).at("body")==body,"v2 reopened body");
        check(fps_rules::identity()==old_hash,"v1 registry changed");
        Json body_v1=body;body_v1.erase("combat");
        const auto v1=Json{{"kind","create_document"},{"documentId",random_uuid()},{"documentKind","scene3d.fps_rules"},
            {"schemaVersion",1},{"body",body_v1}};
        const auto mixed=h.data("document.propose",{{"operations",Json::array({v1})}},project,"1");
        const auto result=h.call("document.validate",{{"proposalId",mixed.at("proposalId")},{"proposalHash",mixed.at("proposalHash")}},project,"1");
        check(!result.at("ok").get<bool>(),"mixed registrations must be rejected");
        h.data("project.close",Json::object(),project,"1");
        const auto catalog=h.data("schema.catalog.list",{{"after",nullptr},{"limit",100}});
        bool found_v3=false;
        for(const auto& row:catalog.at("items"))
            if(row.at("kind")=="scene3d.fps_rules" && row.at("schemaVersion")==3)
                found_v3=row.at("registryHash")==v3_hash;
        check(found_v3,"v3 catalog");
        check(h.data("schema.describe",{{"kind","scene3d.fps_rules"},{"schemaVersion",3}})==fps_rules::describe_v3(),"v3 describe");
        const auto project3=random_uuid();
        h.data("project.create",{{"directory","Defuse.ggproject"},{"name","规则三"},{"projectId",project3},
            {"defaultSceneId",scene},{"settingsId",random_uuid()},{"authoringMode","3d"}});
        auto ops3=ops;
        ops3[1]["schemaVersion"]=3;
        ops3[1]["body"]=defuse;
        const auto p3=h.data("document.propose",{{"operations",ops3}},project3,"0");
        const auto valid3=h.data("document.validate",{{"proposalId",p3.at("proposalId")},{"proposalHash",p3.at("proposalHash")}},project3,"0");
        const auto c3=h.data("document.commit",{{"proposalId",p3.at("proposalId")},{"validatedHash",valid3.at("validatedHash")}},project3,"0");
        check(c3.at("durable")==true && c3.at("revision")=="1","v3 durable commit");
        h.data("project.close",Json::object(),project3,"1");
        h.data("project.open",{{"directory","Defuse.ggproject"},{"mode","read_write"}});
        const auto read3=h.data("project.read",Json::object(),project3);
        check(read3.at("readOnlyReasons").empty() && read3.at("schemaCatalogHash")==v3_hash,"v3 reopened writable");
        const auto doc3=h.data("document.read",{{"documentId",rules}},project3);
        check(doc3.at("schemaVersion")==3 && doc3.at("body")==defuse,"v3 readback");
        h.data("project.close",Json::object(),project3,"1");
        check(fps_rules::identity()==old_hash && fps_rules::identity_v2()==v2_hash,"legacy identity changed");
        std::cout<<"scene3d fps rules v1/v2/v3 passed\n";
        return 0;
    } catch(const std::exception& e) { std::cerr<<e.what()<<"\n";return 1; }
}
