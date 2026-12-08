// 固定步单写执行器；发布帧、入口候选和宿主外部输出分开，暂停不会重复执行指令。
#pragma once
#include "engine/input.hpp"
#include "engine/touch.hpp"
#include "engine/vm.hpp"
#include "engine/world.hpp"
#include "engine/sprite_frame.hpp"
#include "engine/animation.hpp"
#include <memory>
namespace gg::runtime {
enum class RunState {ready,running,paused,stopped,failed};
struct PausedLocation {std::string reason,entity,component,graph,node;std::size_t pc=0;};
struct TickReceipt {
    bool completed=false;
    std::uint64_t executed_tick=0,next_tick=0;
    std::vector<RuntimeCommand> outputs;
    Json diagnostics=Json::array();
    std::optional<PausedLocation> paused;
};
struct InputResetReceipt {std::size_t sources=0,future_updates=0;};
class WorldRunner {
    class Impl;
    std::unique_ptr<Impl> impl_;
public:
    WorldRunner(std::string world_id,const Json& bundle,const std::map<std::string,std::string>& ir_blocks,
        const std::string& profile,const std::string& profile_hash);
    ~WorldRunner();
    RunState state()const;
    std::uint64_t next_tick()const;
    void start();void pause();void resume();void stop();
    InputResetReceipt reset_input();
    void discard_candidate_tick();
    void physical_input(const InputSource& source);
    // 私有渲染/宿主入口；暂停时到达的触点只影响未来采样，不改变当前断点的输入。
    void present_touch_frame(TouchFrame frame);
    void touch_pointer(const TouchPointer& event);
    // 一个真实接触批整批提交；任一事件无效时整批不应用，已发布输入保持原样。
    void touch_pointers(const std::vector<TouchPointer>& events);
    void cancel_touch(std::uint64_t surface_generation);
    std::uint64_t inject(std::uint64_t at_tick,unsigned player,const Json& actions);
    TickReceipt fixed_step(const DebugControl& debug={});
    const SceneWorld& published_scene()const;
    Json physics_body(const std::string& entity)const;
    Json physics_events(std::uint64_t deliver_at_tick)const;
    SpriteFrame sprite_frame(double alpha,std::uint64_t frame_id,std::uint64_t generation)const;
    Json variables(const std::string& entity,const std::string& component)const;
    // 精灵动画开发档：装载前登记动画计划，按轨道注册、目标绑定与初始缩放符号校验；失败抛 Error。
    void attach_animation(AnimationPlan plan);
    // 各 player 的已提交步数、结束状态与采样位置。
    Json animation_state()const;
};
}
