// 场景与后端只在固定步边界交换数值。进入求解后的异常将销毁后端，保留上一份只读状态。
#include "engine/physics_world.hpp"
#include "engine/physics_pairs.hpp"
#include <box2d/box2d.h>
#include <algorithm>
#include <charconv>
#include <cmath>
#include <deque>
#include <limits>
#include <numbers>

namespace gg::runtime::physics {
namespace {
using engine::Vec2;
constexpr double degrees=180.0/std::numbers::pi;
float scalar(double value) {
    require(std::isfinite(value) && std::abs(value)<=std::numeric_limits<float>::max(),"PHYSICS_PROFILE_RANGE");
    return static_cast<float>(value);
}
Vec2 point(const Json& v){return {v.at("x"),v.at("y")};}
b2Vec2 native(Vec2 v){return {scalar(v.x),scalar(v.y)};}
Vec2 vec(b2Vec2 v){return {v.x,v.y};}
Json xy(Vec2 v){return {{"x",v.x},{"y",v.y}};}
HeightInterval height(const EntityState& s){
    return collider_height(s.definition.plane_height,s.height_offset,{s.definition.vertical_min,s.definition.vertical_max});
}
struct Placement {double angle;Vec2 scale;bool descendants_valid;};
std::map<std::string,Placement> placements(const SceneWorld& scene){
    std::map<std::string,Placement> result;
    for(const auto& key:scene.hierarchy_order()) {
        const auto& s=scene.entity(key);
        const auto ancestor=s.definition.parent_id.empty()?Placement{0,{1,1},true}:result.at(s.definition.parent_id);
        const auto local=s.transform.scale;
        if(s.definition.body!=BodyMode::none)require(ancestor.descendants_valid,"PHYSICS_PARENT_TRANSFORM_INVALID");
        result.emplace(key,Placement{ancestor.angle+s.transform.rotation_radians,
            {ancestor.scale.x*local.x,ancestor.scale.y*local.y},
            ancestor.descendants_valid && local.x>0 && local.y>0 &&
            std::abs(local.x-local.y)<=1e-6*std::max(local.x,local.y)});
    }
    return result;
}
unsigned category_number(std::string_view s) {
    unsigned n=32;
    auto [end,error]=std::from_chars(s.data(),s.data()+s.size(),n);
    require(error==std::errc{} && end==s.data()+s.size() && n<32 &&
        (s.size()==1 || s.front()!='0'),"PHYSICS_CATEGORY_PAIR_INVALID");
    return n;
}
CategoryRules rules(const Json& pairs){
    std::vector<std::pair<unsigned,unsigned>> values;
    for(const auto& value:pairs){
        auto s=text(value);auto split=s.find(':');
        require(split!=std::string::npos,"PHYSICS_CATEGORY_PAIR_INVALID");
        values.emplace_back(category_number(std::string_view(s).substr(0,split)),category_number(std::string_view(s).substr(split+1)));
    }
    return CategoryRules::from_pairs(values);
}
struct Material {float density=1,friction=0.2f,restitution=0;};
struct WorldOwner {
    b2WorldId id=b2_nullWorldId;
    void reset() noexcept {if(B2_IS_NON_NULL(id)){b2DestroyWorld(id);id=b2_nullWorldId;}}
    ~WorldOwner(){reset();}
};
bool height_allowed(b2ShapeId a,b2ShapeId b,void*) noexcept {
    const auto* x=static_cast<const ShapeIdentity*>(b2Shape_GetUserData(a));
    const auto* y=static_cast<const ShapeIdentity*>(b2Shape_GetUserData(b));
    return x && y && height_intersects(x->height,y->height);
}
bool pre_solve(b2ShapeId a,b2ShapeId b,b2Manifold*,void* context) noexcept{return height_allowed(a,b,context);}
}

class PhysicsWorld::Impl {
public:
    struct Body {
        std::string component,mode;
        b2BodyId handle;
        double angle;
        Vec2 scale;
        std::vector<std::size_t> shapes;
    };
    struct Target {b2BodyId id; b2Vec2 velocity; float angular;};
    struct Plan {
        const SceneWorld* candidate;
        std::uint64_t mutation;
        std::vector<Target> targets;
        std::vector<std::pair<std::size_t,HeightInterval>> heights;
    };
    const std::string world_id;
    double units,dt;
    CategoryRules categories;
    std::map<std::string,Material> materials;
    std::map<std::string,Body> bodies;
    std::deque<ShapeIdentity> identities;
    std::vector<b2ShapeId> shapes;
    // 句柄先于 userData 析构，构造失败同样释放 C 世界。
    WorldOwner backend;
    std::optional<Plan> plan;
    ContactFrame frame;
    std::map<std::string,Json> states;

    Impl(const SceneWorld& scene,const Json& bundle):world_id(scene.id()),units(bundle.at("unitsPerMeter")),
        dt(1.0/bundle.at("fixedStepHz").get<double>()),categories(rules(bundle.at("physics").at("categoryPairs"))) {
        const auto& profile=bundle.at("physics");
        require(profile.at("profileId")=="gg-box2d-3.1.1-scalar-1" && profile.at("substeps")==4 &&
            profile.at("maxLinearSpeedMetersPerSecond")==200 && (bundle.at("fixedStepHz")==30 ||
            bundle.at("fixedStepHz")==60 || bundle.at("fixedStepHz")==120) && units>0 && units<=100000,"PHYSICS_PROFILE_RANGE");
        for(const auto& m:profile.at("materials")){
            double d=m.at("density"),f=m.at("friction"),r=m.at("restitution");
            require(d>=1e-6 && d<=1e8 && f>=0 && f<=10 && r>=0 && r<=1,"PHYSICS_PROFILE_RANGE");
            require(materials.emplace(text(m.at("id")),Material{scalar(d),scalar(f),scalar(r)}).second,"PHYSICS_MATERIAL_INVALID");
        }
        auto definition=b2DefaultWorldDef();
        definition.gravity=native(point(profile.at("gravityAuthorUnitsPerSecondSquared"))*(1/units));
        definition.workerCount=0;definition.enableSleep=true;definition.enableContinuous=true;definition.maximumLinearSpeed=200;
        backend.id=b2CreateWorld(&definition);
        require(B2_IS_NON_NULL(backend.id),"PHYSICS_WORLD_LIMIT");
        b2World_SetCustomFilterCallback(backend.id,height_allowed,nullptr);
        b2World_SetPreSolveCallback(backend.id,pre_solve,nullptr);
        auto placement=placements(scene);
        const auto& entities=bundle.at("scene").at("entities");
        std::vector<std::string> ordered;
        for(const auto& [id,s]:scene.entities())if(s.definition.body!=BodyMode::none)ordered.push_back(id);
        std::sort(ordered.begin(),ordered.end(),[&](const auto& a,const auto& b){
            return entities.at(a).at("scheduleOrdinal")<entities.at(b).at("scheduleOrdinal");
        });
        for(const auto& id:ordered)add_body(scene.entity(id),placement.at(id),entities.at(id).at("components"));
        for(const auto& [key,b]:bodies)states.emplace(key,snapshot(key,b,b.angle));
    }
    Vec2 location(const EntityState& s)const {
        Vec2 p{s.world.tx/units,s.world.ty/units};
        require(engine::finite(p) && std::abs(p.x)<=10000 && std::abs(p.y)<=10000,"PHYSICS_PROFILE_RANGE");
        return p;
    }
    void add_body(const EntityState& s,Placement p,const Json& components) {
        auto def=b2DefaultBodyDef();
        auto pos=location(s);def.position=native(pos);
        def.rotation=b2MakeRot(scalar(std::remainder(p.angle,2*std::numbers::pi)));
        std::string component,mode="static";double mass=1;
        for(const auto& [id,c]:components.items())if(c.at("enabled")==true && c.at("type")=="physics.body2d"){
            require(component.empty(),"BUNDLE_DUPLICATE_COMPONENT");component=id;
            const auto& data=c.at("data");mode=text(data.at("mode"));mass=data.at("mass");
            require(mass>=1e-6 && mass<=1e8,"PHYSICS_PROFILE_RANGE");
            def.type=mode=="dynamic"?b2_dynamicBody:mode=="kinematic"?b2_kinematicBody:b2_staticBody;
            def.gravityScale=scalar(data.at("gravityScale"));def.fixedRotation=data.at("fixedRotation");
            def.linearDamping=scalar(data.at("linearDamping"));def.angularDamping=scalar(data.at("angularDamping"));
            require(def.linearDamping>=0 && def.angularDamping>=0,"PHYSICS_PROFILE_RANGE");
            def.isBullet=data.at("continuous");
            require(!def.isBullet || def.type==b2_dynamicBody,"PHYSICS_BULLET_MODE_INVALID");
        }
        const auto expected=def.type==b2_dynamicBody?BodyMode::dynamic:def.type==b2_kinematicBody?BodyMode::kinematic:BodyMode::static_body;
        require(expected==s.definition.body && bodies.size()<10000,"PHYSICS_BODY_INVALID");
        Body body{component,mode,b2CreateBody(backend.id,&def),p.angle,p.scale,{}};
        for(const auto& [id,c]:components.items())if(c.at("enabled")==true && c.at("type")=="physics.collider2d")
            add_collider(body,s,id,c.at("data"));
        if(def.type==b2_dynamicBody){
            b2Body_ApplyMassFromShapes(body.handle);
            auto m=b2Body_GetMassData(body.handle);
            m.rotationalInertia=(m.mass>0 && !def.fixedRotation)?scalar(m.rotationalInertia*mass/m.mass):0;
            if(m.mass==0)m.center={0,0};
            m.mass=scalar(mass);b2Body_SetMassData(body.handle,m);
        }
        bodies.emplace(s.definition.id,std::move(body));
    }
    void add_collider(Body& body,const EntityState& state,const std::string& id,const Json& data) {
        const auto kind=text(data.at("shape"));
        GeometryInput geometry{kind=="box"?GeometryKind::box:kind=="circle"?GeometryKind::circle:GeometryKind::convex};
        geometry.center=point(data.at("center"));geometry.box_size=point(data.at("size"));geometry.radius=data.at("radius");
        std::vector<Vec2> vertices;
        if(kind=="polygon"){for(const auto& v:data.at("vertices"))vertices.push_back(point(v));geometry.vertices=vertices;}
        Material material;
        if(!data.at("material").is_null()){
            const auto& ref=data.at("material");auto it=materials.find(text(ref.at("id")));
            require(ref.at("kind")=="document" && ref.at("type")=="physics.material" && ref.at("scopeDocumentId").is_null() &&
                it!=materials.end(),"PHYSICS_MATERIAL_INVALID");material=it->second;
        }
        const unsigned category=data.at("category");const auto mask=categories.mask(category,parse_mask(text(data.at("mask"))));
        for(const auto& piece:bake_geometry(geometry,body.scale,units)){
            require(shapes.size()<40000,"PHYSICS_SHAPE_LIMIT");
            auto shape=b2DefaultShapeDef();shape.isSensor=data.at("sensor");shape.density=shape.isSensor?0:material.density;
            shape.material.friction=material.friction;shape.material.restitution=material.restitution;
            shape.enablePreSolveEvents=!shape.isSensor;shape.updateBodyMass=false;
            shape.filter.categoryBits=category_bit(category);shape.filter.maskBits=std::uint64_t(mask)|query_category_bit;
            identities.push_back({state.definition.id,id,category,mask,shape.isSensor,height(state)});
            shape.userData=&identities.back();
            b2ShapeId handle;
            if(piece.kind==GeometryKind::circle){
                b2Circle circle{native(piece.center),scalar(piece.radius)};
                handle=b2CreateCircleShape(body.handle,&shape,&circle);
            }else{
                b2Vec2 points[B2_MAX_POLYGON_VERTICES];
                const int count=static_cast<int>(piece.vertices.size());
                require(count>=3 && count<=B2_MAX_POLYGON_VERTICES,"PHYSICS_GEOMETRY_INVALID");
                for(int i=0;i<count;++i)points[i]=native(piece.vertices[i]);
                auto hull=b2ComputeHull(points,count);
                require(hull.count==count && b2ValidateHull(&hull),"PHYSICS_GEOMETRY_INVALID");
                auto polygon=b2MakePolygon(&hull,0);
                handle=b2CreatePolygonShape(body.handle,&shape,&polygon);
            }
            require(B2_IS_NON_NULL(handle),"PHYSICS_GEOMETRY_INVALID");body.shapes.push_back(shapes.size());shapes.push_back(handle);
        }
    }
    Json snapshot(const std::string& id,const Body& b,double angle) const {
        auto pos=vec(b2Body_GetPosition(b.handle)),speed=vec(b2Body_GetLinearVelocity(b.handle));
        require(engine::finite(pos) && std::abs(pos.x)<=10000 && std::abs(pos.y)<=10000 &&
            engine::finite(speed) && std::isfinite(angle),"PHYSICS_PROFILE_RANGE");
        return {{"entityId",id},{"bodyComponentId",b.component.empty()?Json(nullptr):Json(b.component)},{"mode",b.mode},
            {"worldPositionAuthorUnits",xy(pos*units)},{"worldRotationDegrees",angle*degrees},
            {"linearVelocityAuthorUnitsPerSecond",xy(speed*units)},{"angularVelocityDegreesPerSecond",b2Body_GetAngularVelocity(b.handle)*degrees},
            {"massKg",b2Body_GetMass(b.handle)},{"awake",b2Body_IsAwake(b.handle)}};
    }
};
PhysicsWorld::PhysicsWorld(const SceneWorld& scene,const Json& bundle):impl_(std::make_unique<Impl>(scene,bundle)){}
PhysicsWorld::~PhysicsWorld()=default;
void PhysicsWorld::abort_prepare() noexcept{impl_->plan.reset();}
const ContactFrame& PhysicsWorld::contacts()const{return impl_->frame;}
const Json& PhysicsWorld::read_body(const std::string& entity)const{
    auto it=impl_->states.find(entity);require(it!=impl_->states.end(),"PHYSICS_BODY_MISSING");return it->second;
}
void PhysicsWorld::prepare(const SceneWorld& scene,std::uint64_t tick){
    auto& w=*impl_;
    require(B2_IS_NON_NULL(w.backend.id) && scene.id()==w.world_id && tick==w.frame.next_tick(),"PHYSICS_STEP_INVALID");
    require(!w.plan,"PHYSICS_PREPARE_CONFLICT");
    auto placements_now=placements(scene);
    Impl::Plan pending{&scene,scene.mutation(),{},{}};
    for(const auto& [id,b]:w.bodies){
        const auto& s=scene.entity(id);auto p=placements_now.at(id);
        require(p.scale.x==b.scale.x && p.scale.y==b.scale.y,"PHYSICS_SHAPE_REBUILD_REQUIRED");
        if(b.mode=="kinematic"){
            const auto delta=w.location(s)-vec(b2Body_GetPosition(b.handle));
            const auto turn=p.angle-b.angle;
            require(engine::length(delta)/w.dt<=200 && std::abs(turn)<=std::numbers::pi/2,"PHYSICS_TARGET_TOO_FAST");
            require(turn==0 || !b2Body_IsFixedRotation(b.handle),"PHYSICS_TARGET_ROTATION_FIXED");
            pending.targets.push_back({b.handle,native(delta*(1/w.dt)),scalar(turn/w.dt)});
        }
        auto h=height(s);
        for(auto i:b.shapes)if(h.min!=w.identities[i].height.min || h.max!=w.identities[i].height.max)
            pending.heights.emplace_back(i,h);
    }
    w.plan=std::move(pending);
}
void PhysicsWorld::commit_step(SceneWorld& scene,std::uint64_t tick){
    auto& w=*impl_;
    require(B2_IS_NON_NULL(w.backend.id) && scene.id()==w.world_id,"PHYSICS_STEP_INVALID");
    if(tick<w.frame.next_tick() && tick+1==w.frame.next_tick())return;
    require(w.plan && tick==w.frame.next_tick() && tick<UINT64_MAX,"PHYSICS_STEP_INVALID");
    require(w.plan->candidate==&scene && w.plan->mutation==scene.mutation(),"PHYSICS_PREPARE_CONFLICT");
    try {
        for(const auto& [index,height]:w.plan->heights)w.identities[index].height=height;
        if(!w.plan->heights.empty()){
            // 后端不会自行重查沉睡或已被高度过滤的接触，重建代理并唤醒动力学。
            for(auto [index,unused]:w.plan->heights){auto f=b2Shape_GetFilter(w.shapes[index]);
                auto off=f;off.maskBits=0;b2Shape_SetFilter(w.shapes[index],off);b2Shape_SetFilter(w.shapes[index],f);}
            for(const auto& [id,b]:w.bodies)if(b.mode=="dynamic")b2Body_SetAwake(b.handle,true);
        }
        for(const auto& t:w.plan->targets){
            b2Body_SetLinearVelocity(t.id,t.velocity);b2Body_SetAngularVelocity(t.id,t.angular);
        }
        b2World_Step(w.backend.id,scalar(w.dt),4);
        auto candidates=collect_contact_candidates(w.backend.id,w.shapes);
        ContactStep step(w.frame,tick);
        for(std::size_t k=candidates.pairs.size();k<candidates.visits;++k)step.try_visit();
        for(const auto& p:candidates.pairs){
            if(!step.try_visit() || !step.observe({p.sensor?ContactKind::sensor:ContactKind::collision,
                {p.entity_a,p.collider_a},{p.entity_b,p.collider_b},p.distance_meters,p.height}))break;
        }
        auto next_frame=std::move(step).finish();
        std::map<std::string,SolverPose> poses;std::map<std::string,Json> states;
        for(auto& [id,b]:w.bodies){
            auto rotation=b2Body_GetRotation(b.handle);
            double delta=std::remainder(b2Rot_GetAngle(rotation)-std::remainder(b.angle,2*std::numbers::pi),2*std::numbers::pi);
            b.angle+=delta;
            states.emplace(id,w.snapshot(id,b,b.angle));
            poses.emplace(id,SolverPose{vec(b2Body_GetPosition(b.handle))*w.units,b.angle});
        }
        scene.apply_solver_poses(poses);
        w.frame=std::move(next_frame);w.states.swap(states);w.plan.reset();
    }catch(...){w.plan.reset();w.backend.reset();throw;}
}
RaycastResult PhysicsWorld::ray(Vec2 origin,Vec2 translation,const QueryFilter& filter)const{
    require(B2_IS_NON_NULL(impl_->backend.id),"PHYSICS_STEP_INVALID");
    return raycast(impl_->backend.id,impl_->units,origin,translation,filter);
}
OverlapResult PhysicsWorld::overlap(engine::Rect bounds,const QueryFilter& filter)const{
    require(B2_IS_NON_NULL(impl_->backend.id),"PHYSICS_STEP_INVALID");
    return overlap_aabb(impl_->backend.id,impl_->units,bounds,filter);
}
}
