// 层级矩阵按拓扑顺序生成；所有候选矩阵有限后才整体切换，视觉高度不影响逻辑位置。
#include "engine/world.hpp"
#include <algorithm>
#include <cmath>
#include <numbers>

namespace gg::runtime {
namespace {
void finite_transform(const RuntimeTransform& value) {
    require(engine::finite(value.position) && engine::finite(value.scale) && std::isfinite(value.rotation_radians),
        "RUNTIME_INVALID_TRANSFORM");
}
engine::Affine2D affine(const RuntimeTransform& value) {
    const auto cosine=std::cos(value.rotation_radians),sine=std::sin(value.rotation_radians);
    return {cosine*value.scale.x,sine*value.scale.x,-sine*value.scale.y,cosine*value.scale.y,value.position.x,value.position.y};
}
void finite_matrix(const engine::Affine2D& value) {
    require(engine::finite({value.a,value.b}) && engine::finite({value.c,value.d}) && engine::finite({value.tx,value.ty}),"RUNTIME_INVALID_TRANSFORM");
}
}
SceneWorld::SceneWorld(std::string world,std::vector<EntityDefinition> definitions):world_id_(std::move(world)) {
    require(uuid(world_id_) && definitions.size()<=10000,"RUNTIME_LIMIT_EXCEEDED");
    auto topology=std::make_shared<Topology>();
    std::set<std::string> ready;
    for(auto& definition:definitions) {
        require(uuid(definition.id) && (definition.author_id.empty() || (uuid(definition.author_id) && uuid(definition.author_document))),"RUNTIME_INVALID_ID");
        finite_transform(definition.transform);
        // 旧 Bundle 的装载约束保留；运行时写入及渲染插值可产生零缩放。
        require(definition.transform.scale.x!=0 && definition.transform.scale.y!=0,"RUNTIME_INVALID_TRANSFORM");
        const auto height=definition.plane_height+definition.height_offset;
        require(std::isfinite(height) && std::isfinite(height+definition.vertical_min) && std::isfinite(height+definition.vertical_max) &&
            definition.vertical_min<=definition.vertical_max && engine::finite(definition.visual_offset),"RUNTIME_INVALID_HEIGHT");
        EntityState state;state.definition=definition;state.transform=definition.transform;state.previous_transform=definition.transform;
        state.height_offset=definition.height_offset;
        require(entities_.emplace(definition.id,std::move(state)).second,"RUNTIME_DUPLICATE_ID");
        auto& branch=topology->branches[definition.id];
        branch.contains_body=definition.body!=BodyMode::none;
        branch.contains_fixed_body=definition.body==BodyMode::static_body || definition.body==BodyMode::dynamic;
        if(!definition.author_id.empty())topology->authors[{definition.author_document,definition.author_id}].push_back(definition.id);
    }
    for(const auto& [id,state]:entities_) {
        const auto& parent=state.definition.parent_id;
        if(parent.empty())ready.insert(id);
        else {require(entities_.contains(parent),"RUNTIME_INVALID_PARENT");topology->branches.at(parent).children.push_back(id);}
    }
    while(!ready.empty()) {
        const auto id=*ready.begin();ready.erase(ready.begin());topology->indices[id]=topology->order.size();topology->order.push_back(id);
        for(const auto& child:topology->branches.at(id).children)ready.insert(child);
    }
    require(topology->order.size()==entities_.size(),"DEPENDENCY_CYCLE");
    for(const auto& id:topology->order) {
        auto& state=entities_.at(id);
        state.world=affine(state.transform);
        const auto& parent=state.definition.parent_id;
        if(!parent.empty())state.world=entities_.at(parent).world*state.world;
        finite_matrix(state.world);
    }
    // 层级和刚体模式在本版 World 生命周期内固定，逆拓扑汇总后守卫无需逐次搜整棵树。
    for(auto it=topology->order.rbegin();it!=topology->order.rend();++it) {
        const auto& parent=entities_.at(*it).definition.parent_id;
        if(parent.empty())continue;
        const auto& child=topology->branches.at(*it);
        auto& branch=topology->branches.at(parent);
        branch.contains_body|=child.contains_body;
        branch.contains_fixed_body|=child.contains_fixed_body;
    }
    topology_=std::move(topology);
    begin_fixed_step();
}
const EntityState& SceneWorld::entity(const std::string& id)const {
    require(entities_.contains(id),"RUNTIME_ENTITY_MISSING");return entities_.at(id);
}
std::size_t SceneWorld::matrix_index(const std::string& id)const {
    const auto it=topology_->indices.find(id);
    require(it!=topology_->indices.end(),"RUNTIME_ENTITY_MISSING");
    return it->second;
}
Json SceneWorld::entity_reference(const std::string& id)const {
    (void)entity(id);return {{"kind","entity"},{"id",id},{"type","entity"},{"scopeDocumentId",world_id_}};
}
Json SceneWorld::bind_entity(const Json& reference,const std::map<std::pair<std::string,std::string>,std::string>& overrides)const {
    require(reference.is_object() && reference.value("kind","")=="entity" && reference.value("type","")=="entity" &&
        reference.contains("scopeDocumentId") && reference.at("scopeDocumentId").is_string(),"RUNTIME_INVALID_REFERENCE");
    const auto key=std::pair{text(reference.at("scopeDocumentId")),text(reference.at("id"))};
    std::string selected;
    if(overrides.contains(key)) {
        selected=overrides.at(key);const auto& target=entity(selected).definition;
        require(target.author_document==key.first && target.author_id==key.second,"RUNTIME_INVALID_REFERENCE");
    } else {
        require(topology_->authors.contains(key),"RUNTIME_INVALID_REFERENCE");const auto& candidates=topology_->authors.at(key);
        require(candidates.size()==1,"RUNTIME_AMBIGUOUS_REFERENCE");selected=candidates.front();
    }
    return entity_reference(selected);
}
EntityState& SceneWorld::resolve(const Json& reference) {
    require(reference.is_object() && reference.size()==4 && reference.contains("kind") && reference["kind"]=="entity" &&
        reference.contains("type") && reference["type"]=="entity" && reference.contains("scopeDocumentId") &&
        reference["scopeDocumentId"]==world_id_ && reference.contains("id") && reference["id"].is_string(),"RUNTIME_INVALID_REFERENCE");
    auto found=entities_.find(reference["id"].get_ref<const std::string&>());
    require(found!=entities_.end(),"RUNTIME_INVALID_REFERENCE");
    return found->second;
}
void SceneWorld::begin_fixed_step() {
    for(auto& [id,state]:entities_){state.previous_transform=state.transform;state.previous_world=state.world;}
}
std::vector<engine::Affine2D> SceneWorld::interpolated_matrices(double alpha)const {
    require(std::isfinite(alpha) && alpha>=0 && alpha<=1,"RUNTIME_INVALID_ALPHA");
    std::vector<engine::Affine2D> result;
    result.reserve(topology_->order.size());
    auto lerp=[alpha](engine::Vec2 x,engine::Vec2 y)->engine::Vec2 {
        return {std::lerp(x.x,y.x,alpha),std::lerp(x.y,y.y,alpha)};
    };
    for(const auto& id:topology_->order) {
        const auto& state=entities_.at(id);
        if(alpha==0 || alpha==1) {
            result.push_back(alpha==0?state.previous_world:state.world);
            continue;
        }
        const auto& a=state.previous_transform;const auto& b=state.transform;
        // 渲染沿最短弧并允许镜像穿零；在局部空间插值后再组合父矩阵，以保留剪切。
        auto matrix=affine({lerp(a.position,b.position),engine::interpolate_rotation_radians(a.rotation_radians,b.rotation_radians,alpha),
            lerp(a.scale,b.scale)});
        const auto& parent=state.definition.parent_id;
        if(!parent.empty())matrix=result.at(topology_->indices.at(parent))*matrix;
        finite_matrix(matrix);
        result.push_back(matrix);
    }
    return result;
}
Json SceneWorld::author_projection(const std::string& id)const {
    const auto& state=entity(id);const auto& value=state.transform;
    return {{"id",id},{"authorId",state.definition.author_id.empty()?Json(nullptr):Json(state.definition.author_id)},
        {"transform",{{"x",value.position.x},{"y",value.position.y},{"rotation",value.rotation_radians*(180/std::numbers::pi)},
            {"scaleX",value.scale.x},{"scaleY",value.scale.y}}}};
}
void SceneWorld::swap(SceneWorld& other)noexcept {
    std::swap(mutation_,other.mutation_);
    world_id_.swap(other.world_id_);
    entities_.swap(other.entities_);
    topology_.swap(other.topology_);
}

void SceneTransformEntry::charge_matrix() const {
    require(remaining_>0,"TRANSFORM_WORK_BUDGET");
    --remaining_;
}

void SceneTransformEntry::remember(EntityState& state) {
    require(scene_.mutation_<UINT64_MAX,"RUNTIME_SEQUENCE_EXHAUSTED");
    if(!undo_.contains(&state))
        undo_.emplace(&state,Saved{state.transform,state.world,state.height_offset,state.sprite_tints});
    ++scene_.mutation_;
}

void SceneWorld::apply_solver_poses(const std::map<std::string,SolverPose>& poses) {
    if(poses.empty())return;
    require(mutation_<UINT64_MAX,"RUNTIME_SEQUENCE_EXHAUSTED");
    // 父刚体也可能在本步内运动，按拓扑从新的父姿态换回局部位置和逻辑多圈角。
    std::vector<double> angles(topology_->order.size());
    std::size_t accepted=0;
    for(const auto& id:topology_->order) {
        auto& state=entities_.at(id);
        const auto& parent=state.definition.parent_id;
        const auto parent_angle=parent.empty()?0.0:angles[matrix_index(parent)];
        auto found=poses.find(id);
        if(found!=poses.end()) {
            require(state.definition.body!=BodyMode::none,"PHYSICS_BODY_MISSING");
            auto local=found->second.position;
            if(!parent.empty()){
                auto inverse=entity(parent).world.inverse(engine::geometry_epsilon);
                require(inverse.has_value(),"TRANSFORM_SINGULAR");
                local=inverse->point(local);
            }
            state.transform.position=local;
            state.transform.rotation_radians=found->second.rotation_radians-parent_angle;
            finite_transform(state.transform);
            ++accepted;
        }
        angles[matrix_index(id)]=parent_angle+state.transform.rotation_radians;
        state.world=affine(state.transform);
        if(!parent.empty())state.world=entity(parent).world*state.world;
        finite_matrix(state.world);
    }
    require(accepted==poses.size(),"PHYSICS_BODY_MISSING");
    ++mutation_;
}

SceneTransformEntry::~SceneTransformEntry() {
    // 原值直接回填，无分配、无矩阵求值；即使整个 tick 的预算耗尽仍能恢复。
    for(auto& [state,saved]:undo_) {
        state->transform=saved.transform;
        state->world=saved.world;
        state->height_offset=saved.height_offset;
        state->sprite_tints.swap(saved.sprite_tints);
    }
}

void SceneTransformEntry::check_movable(const EntityState& state) const {
    require(!scene_.topology_->branches.at(state.definition.id).contains_fixed_body,"BODY_TRANSFORM_FORBIDDEN");
}

engine::Affine2D SceneTransformEntry::inverse_parent(const EntityState& state,const char* error) const {
    charge_matrix();
    auto inverse=scene_.entity(state.definition.parent_id).world.inverse(engine::geometry_epsilon);
    require(inverse.has_value(),error);
    return *inverse;
}

void SceneTransformEntry::replace(EntityState& target,const RuntimeTransform& transform) {
    // 先算完受影响的子树，连同日志分配都成功后一次切换；同一入口后续查询可立即看到结果。
    struct Pending {EntityState* state;engine::Affine2D matrix;};
    std::vector<Pending> pending;
    finite_transform(transform);
    charge_matrix();
    auto root=affine(transform);
    if(!target.definition.parent_id.empty()) {
        charge_matrix();
        root=scene_.entity(target.definition.parent_id).world*root;
    }
    finite_matrix(root);
    pending.push_back({&target,root});
    for(std::size_t i=0;i<pending.size();++i) {
        const auto& children=scene_.topology_->branches.at(pending[i].state->definition.id).children;
        if(children.empty())continue;
        // 同一父矩阵取一次，在本次求值中供所有直接子实体复用。
        charge_matrix();
        const auto parent=pending[i].matrix;
        for(const auto& id:children) {
            charge_matrix();
            auto& child=scene_.entities_.at(id);
            auto matrix=parent*affine(child.transform);
            finite_matrix(matrix);
            pending.push_back({&child,matrix});
        }
    }
    for(auto& item:pending)remember(*item.state);
    for(auto& item:pending)item.state->world=item.matrix;
    target.transform=transform;
}

engine::Vec2 SceneTransformEntry::position(const Json& ref) const {
    const auto& state=scene_.resolve(ref);
    charge_matrix();
    return {state.world.tx,state.world.ty};
}
engine::Vec2 SceneTransformEntry::local_position(const Json& ref) const {return scene_.resolve(ref).transform.position;}
engine::Vec2 SceneTransformEntry::local_scale(const Json& ref) const {return scene_.resolve(ref).transform.scale;}
double SceneTransformEntry::height(const Json& ref) const {return scene_.resolve(ref).height();}
double SceneTransformEntry::local_rotation_degrees(const Json& ref) const {
    const double degrees=scene_.resolve(ref).transform.rotation_radians*(180/std::numbers::pi);
    require(std::isfinite(degrees),"RUNTIME_INVALID_TRANSFORM");
    return degrees;
}
engine::Vec2 SceneTransformEntry::local_to_world(const Json& ref,engine::Vec2 point) const {
    const auto& state=scene_.resolve(ref);
    require(engine::finite(point),"RUNTIME_INVALID_TRANSFORM");
    charge_matrix();
    auto result=state.world.point(point);
    require(engine::finite(result),"RUNTIME_INVALID_TRANSFORM");
    return result;
}
engine::Vec2 SceneTransformEntry::world_to_local(const Json& ref,engine::Vec2 point) const {
    const auto& state=scene_.resolve(ref);
    require(engine::finite(point),"RUNTIME_INVALID_TRANSFORM");
    charge_matrix();
    auto inverse=state.world.inverse(engine::geometry_epsilon);
    require(inverse.has_value(),"TRANSFORM_SINGULAR");
    auto result=inverse->point(point);
    require(engine::finite(result),"RUNTIME_INVALID_TRANSFORM");
    return result;
}
void SceneTransformEntry::translate(const Json& ref,engine::Vec2 delta) {
    auto& state=scene_.resolve(ref);
    require(engine::finite(delta),"RUNTIME_INVALID_TRANSFORM");
    require(state.definition.body==BodyMode::none || state.definition.body==BodyMode::kinematic,"BODY_TRANSLATE_FORBIDDEN");
    check_movable(state);
    if(!state.definition.parent_id.empty())delta=inverse_parent(state,"RUNTIME_SINGULAR_PARENT").direction(delta);
    auto transform=state.transform;
    transform.position=transform.position+delta;
    replace(state,transform);
}
void SceneTransformEntry::set_local_position(const Json& ref,engine::Vec2 position) {
    auto& state=scene_.resolve(ref);
    check_movable(state);
    auto transform=state.transform;
    transform.position=position;
    replace(state,transform);
}
void SceneTransformEntry::set_world_position(const Json& ref,engine::Vec2 position) {
    auto& state=scene_.resolve(ref);
    require(engine::finite(position),"RUNTIME_INVALID_TRANSFORM");
    check_movable(state);
    auto transform=state.transform;
    transform.position=state.definition.parent_id.empty()?position:inverse_parent(state,"TRANSFORM_SINGULAR").point(position);
    replace(state,transform);
}
void SceneTransformEntry::set_local_rotation_degrees(const Json& ref,double degrees) {
    auto& state=scene_.resolve(ref);
    check_movable(state);
    auto transform=state.transform;
    transform.rotation_radians=degrees*(std::numbers::pi/180);
    replace(state,transform);
}
void SceneTransformEntry::set_local_rotation_radians(const Json& ref,double radians) {
    auto& state=scene_.resolve(ref);
    check_movable(state);
    auto transform=state.transform;
    transform.rotation_radians=radians;
    replace(state,transform);
}
void SceneTransformEntry::set_tint(const Json& ref,const std::string& component,std::array<std::uint8_t,4> rgba) {
    auto& state=scene_.resolve(ref);
    remember(state);
    state.sprite_tints.insert_or_assign(component,rgba);
}
void SceneTransformEntry::set_local_scale(const Json& ref,engine::Vec2 scale) {
    auto& state=scene_.resolve(ref);
    require(!scene_.topology_->branches.at(state.definition.id).contains_body,"BODY_SCALE_FORBIDDEN");
    auto transform=state.transform;
    transform.scale=scale;
    replace(state,transform);
}
void SceneTransformEntry::set_height(const Json& ref,double height) {
    auto& state=scene_.resolve(ref);
    require(state.definition.body==BodyMode::none || state.definition.body==BodyMode::kinematic,"BODY_TRANSFORM_FORBIDDEN");
    const double offset=height-state.definition.plane_height;
    const double foot=state.definition.plane_height+offset;
    require(std::isfinite(offset) && std::isfinite(foot) && std::isfinite(foot+state.definition.vertical_min) &&
        std::isfinite(foot+state.definition.vertical_max),"RUNTIME_INVALID_HEIGHT");
    remember(state);
    state.height_offset=offset;
}
}
