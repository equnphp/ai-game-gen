// 使用真实 Core 任务入口检查两代规则的隔离、事务与重开。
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
        std::cout<<"scene3d fps rules v2 passed\n";
        return 0;
    } catch(const std::exception& e) { std::cerr<<e.what()<<"\n";return 1; }
}
