// World持有运行态副本；作者数据只通过显式回写提案保存，不共享可写JSON对象。
#pragma once
#include "core/schema/value.hpp"
#include "engine/math2d.hpp"
#include <array>
#include <map>
#include <memory>
#include <optional>
#include <set>

namespace gg::runtime {
struct RuntimeTransform {engine::Vec2 position{};double rotation_radians=0;engine::Vec2 scale{1,1};};
struct SolverPose {engine::Vec2 position;double rotation_radians;};
enum class BodyMode {none,static_body,kinematic,dynamic};
struct EntityDefinition {
    std::string id,author_id,author_document,parent_id;
    RuntimeTransform transform;
    BodyMode body=BodyMode::none;
    double plane_height=0,height_offset=0,vertical_min=0,vertical_max=0;
    engine::Vec2 visual_offset{};
};
struct EntityState {
    EntityDefinition definition;
    // 每个精灵组件独立覆盖颜色。没有覆盖的组件沿用静态渲染绑定。
    std::map<std::string,std::array<std::uint8_t,4>> sprite_tints;
    RuntimeTransform transform,previous_transform;
    engine::Affine2D world,previous_world;
    double height_offset=0;
    double height() const {return definition.plane_height+height_offset;}
};
class SceneWorld {
    friend class SceneTransformEntry;
    struct Branch {
        std::vector<std::string> children;
        bool contains_body=false,contains_fixed_body=false;
    };
    struct Topology {
        std::vector<std::string> order;
        std::map<std::string,std::size_t> indices;
        std::map<std::pair<std::string,std::string>,std::vector<std::string>> authors;
        std::map<std::string,Branch> branches;
    };
    // 已发布快照与候选态共享只读层级；每个固定步只复制需要隔离的实体状态。
    std::shared_ptr<const Topology> topology_;
    std::string world_id_;
    std::uint64_t mutation_=0;
    std::map<std::string,EntityState> entities_;
    EntityState& resolve(const Json& runtime_reference);
public:
    SceneWorld(std::string world_id,std::vector<EntityDefinition> entities);
    const std::string& id()const{return world_id_;}
    const std::map<std::string,EntityState>& entities()const{return entities_;}
    const EntityState& entity(const std::string& id)const;
    // 插值矩阵按父子拓扑输出，实体的字典顺序不等于绘制时的矩阵索引。
    std::size_t matrix_index(const std::string& id)const;
    const std::vector<std::string>& hierarchy_order()const{return topology_->order;}
    std::uint64_t mutation()const{return mutation_;}
    // 只允许固定步候选接受求解结果，上一提交帧的插值端点保持到发布。
    void apply_solver_poses(const std::map<std::string,SolverPose>& poses);
    Json entity_reference(const std::string& id) const;
    Json bind_entity(const Json& author_reference,const std::map<std::pair<std::string,std::string>,std::string>& overrides={}) const;
    void begin_fixed_step();
    void swap(SceneWorld& other)noexcept;
    std::vector<engine::Affine2D> interpolated_matrices(double alpha) const;
    Json author_projection(const std::string& id) const;
};

// 每个脚本入口独占候选场景，保存首次写入前的值。暂停保留入口，异常析构时全部还原。
class SceneTransformEntry {
    struct Saved {
        RuntimeTransform transform;
        engine::Affine2D world;
        double height_offset;
        decltype(EntityState::sprite_tints) sprite_tints;
    };
    SceneWorld& scene_;
    std::size_t& remaining_;
    std::map<EntityState*,Saved> undo_;
    void charge_matrix() const;
    void remember(EntityState& state);
    void replace(EntityState& target,const RuntimeTransform& transform);
    void check_movable(const EntityState& state) const;
    engine::Affine2D inverse_parent(const EntityState& state,const char* error) const;
public:
    static constexpr std::size_t tick_budget=200000;
    SceneTransformEntry(SceneWorld& scene,std::size_t& remaining):scene_(scene),remaining_(remaining){}
    SceneTransformEntry(const SceneTransformEntry&)=delete;
    SceneTransformEntry& operator=(const SceneTransformEntry&)=delete;
    ~SceneTransformEntry();
    void commit() noexcept {undo_.clear();}
    engine::Vec2 position(const Json& ref) const;
    engine::Vec2 local_position(const Json& ref) const;
    double local_rotation_degrees(const Json& ref) const;
    engine::Vec2 local_scale(const Json& ref) const;
    double height(const Json& ref) const;
    engine::Vec2 local_to_world(const Json& ref,engine::Vec2 point) const;
    engine::Vec2 world_to_local(const Json& ref,engine::Vec2 point) const;
    void translate(const Json& ref,engine::Vec2 delta);
    void set_local_position(const Json& ref,engine::Vec2 position);
    void set_world_position(const Json& ref,engine::Vec2 position);
    void set_local_rotation_degrees(const Json& ref,double degrees);
    void set_local_rotation_radians(const Json& ref,double radians);
    void set_local_scale(const Json& ref,engine::Vec2 scale);
    // 动画写入精灵颜色覆盖；与变换同一事务提交或回滚，不修改静态绑定。
    void set_tint(const Json& ref,const std::string& component,std::array<std::uint8_t,4> rgba);
    void set_height(const Json& ref,double height);
};
}
