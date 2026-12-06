// 走真实 SceneWorld 发布和 Box2D 固定步，夹具无 GUI、网络或工程写入。
#include "engine/physics_world.hpp"
#include <array>
#include <cmath>
#include <cstdio>
#include <iostream>

namespace {
using namespace gg;
using namespace gg::engine;
using namespace gg::runtime;
using namespace gg::runtime::physics;

std::string id(unsigned value) {
    std::array<char,37> out{};
    std::snprintf(out.data(),out.size(),"00000000-0000-4000-8000-%012x",value);
    return out.data();
}
void check(bool condition,const char* message) {
    if(!condition)throw std::runtime_error(message);
}
bool near(double measured,double expected,double tolerance) {
    return std::abs(measured-expected)<=tolerance;
}
template<class F> void reject(F action,std::string_view expected) {
    try {action();}
    catch(const Error& error) {
        if(error.code==expected)return;
        throw std::runtime_error("Expected "+std::string(expected)+", observed "+error.code);
    }
    throw std::runtime_error("Expected rejection "+std::string(expected));
}
Json xy(double x,double y) {return {{"x",x},{"y",y}};}
Json body(unsigned key,const char* mode) {
    return {{"id",id(key)},{"type","physics.body2d"},{"schemaVersion",1},{"enabled",true},
        {"data",{{"mode",mode},{"mass",2},{"gravityScale",1},{"fixedRotation",true},
                 {"linearDamping",0},{"angularDamping",0},{"continuous",false}}}};
}
Json collider(unsigned key,const char* kind,Vec2 size,double radius) {
    return {{"id",id(key)},{"type","physics.collider2d"},{"schemaVersion",1},{"enabled",true},
        {"data",{{"shape",kind},{"center",xy(0,0)},{"size",xy(size.x,size.y)},{"radius",radius},
            {"vertices",Json::array()},{"sensor",false},{"category",0},{"mask","00000001"},{"material",nullptr}}}};
}
struct Fixture {
    std::vector<EntityDefinition> definitions;
    Json entities=Json::object();
    void add(unsigned key,Vec2 position,BodyMode mode,HeightInterval vertical,std::initializer_list<Json> components) {
        EntityDefinition entity;
        entity.id=id(key);entity.author_id=id(key);entity.author_document=id(901);
        entity.transform.position=position;entity.body=mode;
        entity.vertical_min=vertical.min;entity.vertical_max=vertical.max;
        Json indexed=Json::object();
        for(const auto& component:components)indexed[text(component.at("id"))]=component;
        entities[entity.id]={{"scheduleOrdinal",definitions.size()},{"components",std::move(indexed)}};
        definitions.push_back(std::move(entity));
    }
    SceneWorld world()const {return SceneWorld(id(900),definitions);}
    Json bundle(double gravity=98.0665)const {
        return {{"unitsPerMeter",10},{"fixedStepHz",60},{"scene",{{"entities",entities}}},
            {"physics",{{"profileId","gg-box2d-3.1.1-scalar-1"},{"gravityAuthorUnitsPerSecondSquared",xy(0,gravity)},
                {"substeps",4},{"maxLinearSpeedMetersPerSecond",200},{"categoryPairs",{"0:0"}},
                {"materials",Json::array()}}}};
    }
};
bool pair_is(const ContactPair& pair,unsigned a,unsigned b) {
    return pair.a.entity_id==id(a) && pair.b.entity_id==id(b);
}
double pos_y(const PhysicsWorld& physics,unsigned key) {
    return physics.read_body(id(key)).at("worldPositionAuthorUnits").at("y");
}

void landing() {
    Fixture fixture;
    fixture.add(1,{0,30},BodyMode::static_body,{0,0},{collider(101,"box",{40,2},1)});
    fixture.add(2,{0,8},BodyMode::dynamic,{0,0},{body(102,"dynamic"),collider(103,"box",{4,4},1)});
    fixture.add(3,{10,8},BodyMode::dynamic,{10,10},{body(104,"dynamic"),collider(105,"box",{4,4},1)});
    auto published=fixture.world();
    PhysicsWorld physics(published,fixture.bundle());
    check(physics.read_body(id(1)).at("mode")=="static" &&
        physics.read_body(id(1)).at("bodyComponentId").is_null(),"implicit static must have no body component");
    check(near(physics.read_body(id(2)).at("massKg"),2,1e-5),"dynamic mass");
    reject([&]{
        auto candidate=published;std::size_t budget=SceneTransformEntry::tick_budget;
        SceneTransformEntry edit(candidate,budget);
        edit.translate(candidate.entity_reference(id(1)),{1,0});
    },"BODY_TRANSLATE_FORBIDDEN");

    unsigned enters=0;
    for(std::uint64_t tick=0;tick<150;++tick) {
        auto candidate=published;candidate.begin_fixed_step();
        const auto last=physics.read_body(id(2));
        physics.prepare(candidate,tick);
        check(physics.read_body(id(2))==last && physics.contacts().next_tick()==tick,"prepare changed published physics");
        physics.commit_step(candidate,tick);
        check(physics.contacts().next_tick()==tick+1 && physics.contacts().events_for_tick(tick).empty(),
            "contact event delivered inside detecting tick");
        for(const auto& event:physics.contacts().events_for_tick(tick+1)) {
            check(pair_is(event.pair,1,2),"height-separated body emitted a contact");
            check(event.detected_at_tick==tick && event.deliver_at_tick==tick+1,"event is not next-tick");
            if(event.kind==ContactEventKind::collision_enter)++enters;
        }
        check(near(candidate.entity(id(2)).world.ty,pos_y(physics,2),1e-6),"scene pose differs from solver readback");
        published.swap(candidate);
    }
    // 允许 Box2D 接触 slop 和静止期中的小误差，且要求求解器确实稳定。
    check(near(pos_y(physics,2),27,0.2) &&
        std::abs(physics.read_body(id(2)).at("linearVelocityAuthorUnitsPerSecond").at("y").get<double>())<0.1,
        "dynamic box did not settle on the floor");
    check(pos_y(physics,3)>80,"height-separated box did not fall through the floor");
    const auto active=physics.contacts().active_pairs();
    check(enters==1 && active.size()==1 && pair_is(active.front(),1,2),"wrong stable business contacts");
    check(near(published.entity(id(1)).world.ty,30,1e-6),"implicit static moved during solve");
    std::cout<<"landing y="<<pos_y(physics,2)<<", height-separated y="<<pos_y(physics,3)<<", enter events="<<enters<<"\n";
}

void queries() {
    Fixture fixture;
    fixture.add(10,{60,20},BodyMode::static_body,{4,6},{collider(110,"circle",{2,2},10)});
    auto scene=fixture.world();
    PhysicsWorld physics(scene,fixture.bundle(0));
    const QueryFilter on_boundary{{6,6},1,false,8}, above{{6.1,9},1,false,8}, blocked{{4,6},0,false,8};
    const auto ray=physics.ray({30,20},{60,0},on_boundary);
    check(ray.hits.size()==1 && !ray.truncated && ray.hits.front().entity==id(10) &&
        ray.hits.front().collider==id(110) && !ray.hits.front().initial_overlap &&
        near(ray.hits.front().fraction,1.0/3.0,1e-5) && near(ray.hits.front().point.x,50,1e-4) &&
        near(ray.hits.front().normal.x,-1,1e-5),"actual circle ray hit, normal and author units");
    const auto inside=physics.ray({60,20},{60,0},on_boundary);
    check(inside.hits.size()==1 && inside.hits.front().initial_overlap && inside.hits.front().fraction==0 &&
        inside.hits.front().normal.x==0 && inside.hits.front().normal.y==0,"initial overlap ray semantics");
    check(physics.ray({30,20},{60,0},above).hits.empty() &&
        physics.ray({30,20},{60,0},blocked).hits.empty(),"ray filters");
    const Rect tangent{{70,20},{71,21}}, corner{{69,29},{70,30}};
    const auto touching=physics.overlap(tangent,on_boundary);
    check(touching.colliders.size()==1 && touching.colliders.front().collider==id(110),"closed overlap/height boundary");
    check(physics.overlap(corner,on_boundary).colliders.empty(),"AABB false-positive accepted as actual intersection");
    check(physics.overlap(tangent,above).colliders.empty(),"height-separated overlap");
    std::cout<<"ray fraction="<<ray.hits.front().fraction<<", tangent overlap accepted, AABB corner rejected\n";
}

void move(SceneWorld& candidate,unsigned key,Vec2 position) {
    auto budget=SceneTransformEntry::tick_budget;
    SceneTransformEntry edit(candidate,budget);
    edit.set_world_position(candidate.entity_reference(id(key)),position);
    edit.commit();
}
void transaction() {
    Fixture fixture;
    fixture.add(20,{0,0},BodyMode::kinematic,{0,0},{body(120,"kinematic"),collider(121,"box",{4,4},1)});
    fixture.add(21,{10,0},BodyMode::dynamic,{0,0},{body(122,"dynamic"),collider(123,"box",{4,4},1)});
    auto published=fixture.world();
    PhysicsWorld physics(published,fixture.bundle());
    const auto old_kinematic=physics.read_body(id(20)), old_dynamic=physics.read_body(id(21));
    const auto unchanged=[&] {
        check(physics.read_body(id(20))==old_kinematic && physics.read_body(id(21))==old_dynamic &&
            physics.contacts().next_tick()==0 && published.entity(id(20)).world.tx==0,
            "discarded prepare or failed commit touched published state");
    };
    auto too_fast=published;too_fast.begin_fixed_step();move(too_fast,20,{40,0});
    reject([&]{physics.prepare(too_fast,0);},"PHYSICS_TARGET_TOO_FAST");unchanged();
    auto candidate=published;candidate.begin_fixed_step();move(candidate,20,{5,0});
    physics.prepare(candidate,0);unchanged();
    {
        // 即使入口回滚还原数值，冻结计划仍须检测到 mutation counter 已变化。
        auto budget=SceneTransformEntry::tick_budget;
        SceneTransformEntry abandoned(candidate,budget);
        abandoned.set_world_position(candidate.entity_reference(id(20)),{6,0});
    }
    check(candidate.entity(id(20)).world.tx==5,"entry rollback did not restore candidate");
    reject([&]{physics.commit_step(candidate,0);},"PHYSICS_PREPARE_CONFLICT");unchanged();
    physics.abort_prepare();physics.abort_prepare();unchanged();
    reject([&]{physics.commit_step(candidate,0);},"PHYSICS_STEP_INVALID");unchanged();

    physics.prepare(candidate,0);
    auto wrong_object=candidate;
    reject([&]{physics.commit_step(wrong_object,0);},"PHYSICS_PREPARE_CONFLICT");unchanged();
    physics.commit_step(candidate,0);
    check(near(candidate.entity(id(20)).world.tx,5,0.01),"kinematic target not applied");
    const auto committed=physics.read_body(id(21));
    check(pos_y(physics,21)>0 && physics.contacts().next_tick()==1,"valid step did not perform integration");
    const auto mutation=candidate.mutation();
    physics.commit_step(candidate,0);
    check(physics.read_body(id(21))==committed && physics.contacts().next_tick()==1 &&
        candidate.mutation()==mutation,"repeat commit integrated or changed the scene twice");
    published.swap(candidate);
    auto next=published;next.begin_fixed_step();
    physics.prepare(next,1);physics.commit_step(next,1);
    check(pos_y(physics,21)>committed.at("worldPositionAuthorUnits").at("y").get<double>() &&
        physics.contacts().next_tick()==2,"new step did not advance");
    reject([&]{physics.commit_step(next,0);},"PHYSICS_STEP_INVALID");
    std::cout<<"too-fast/rollback/wrong-candidate rejected before solver; duplicate commit preserved tick and state\n";
}
}

int main(int argc,char** argv) try {
    check(argc==2,"select landing, queries or transaction");
    const std::string_view test=argv[1];
    if(test=="landing")landing();
    else if(test=="queries")queries();
    else if(test=="transaction")transaction();
    else throw std::runtime_error("unknown fixed-step regression");
    return 0;
} catch(const std::exception& error) {
    std::cerr<<error.what()<<'\n';
    return 1;
}
