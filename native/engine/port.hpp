// 运行端口是单写actor；宿主只通过受限资源消息和帧调度推进，不因查询偷偷执行tick。
#pragma once
#include "engine/resource.hpp"
#include "engine/touch.hpp"
#include <memory>
namespace gg::runtime {
struct PortConfig {
    std::string epoch,profile_id,profile_hash,build,adapter;
    bool development=false;
    std::function<std::string()> new_id;
    std::function<void(const Json&)> host_request;
};
class RuntimePort {
    class Impl;
    std::unique_ptr<Impl> impl_;
public:
    explicit RuntimePort(PortConfig);
    ~RuntimePort();
    // 原生开发驱动在 actor 调度片之间读取上一完整物理快照。
    const WorldRunner& published_world(const std::string& runtime)const;
    std::string submit(std::string_view request);
    void resource_complete(const Json& result);
    bool accepts_completion(const Json& result)const;
    // 内部调度片；ABI层验证单调宿主时钟与生命周期后调用，单位为毫秒。
    unsigned advance(double elapsed_ms,unsigned maximum_steps);
    unsigned pending_flags()const;
    void lifecycle(unsigned event);
    // 只供持有当前实例与世界身份的宿主调用；外部 RuntimePort JSON 和 Game ABI 保持原版本。
    void present_touch_frame(const std::string& runtime,TouchFrame frame);
    void touch_pointer(const std::string& runtime,const std::string& world,const TouchPointer& point);
    void cancel_touch(const std::string& runtime,const std::string& world,std::uint64_t surface_generation);
    // 私有触控桥（仅同代可信 Host）：命中帧引用宿主已回执 submitted 的真实渲染帧，
    // 相机平面取自该帧；frame 尚未绘制抛 TOUCH_FRAME_NOT_DRAWN。接触批整批提交。
    void present_touch_surface(const std::string& runtime,std::uint64_t frame_id,std::uint64_t surface_generation,
        const engine::Affine2D& surface_to_local);
    void touch_pointers(const std::string& runtime,const std::vector<TouchPointer>& events);
    void cancel_touch(const std::string& runtime,std::uint64_t surface_generation);
    // 以下三项只供持有当前实例的音频开发驱动调用；RuntimePort JSON 与 Game ABI 保持原版本。
    // 已提交固定步之后的逻辑音源快照，只含仍在进行或等待回执的音源。
    Json audio_snapshot(const std::string& runtime)const;
    // 当前运行实例的音频代次；宿主回执与事件必须带同一代次，迟到的旧代次一律丢弃。
    std::uint64_t audio_generation(const std::string& runtime)const;
    // 外层先按 Host IO 消息 schema 校验，再把回执或事件交给同代实例；返回是否被采纳。
    bool audio_complete(const std::string& runtime,std::uint64_t generation,const Json& message);
};
}
