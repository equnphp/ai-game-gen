// 仅世界 actor 和可信渲染宿主使用。布局与相机必须来自最后实际绘制的同一帧。
#pragma once
#include "engine/camera.hpp"
#include "engine/input.hpp"
#include <array>
#include <memory>

namespace gg::runtime {
struct TouchSpace {
    engine::Rect bounds;
    std::optional<engine::Affine2D> surface_to_local;
    bool contains(engine::Vec2 surface) const;
};
enum class TouchKind { pass, block, button, stick, dpad };
struct TouchItem {
    std::string root, node, control;
    std::uint64_t generation=0, paint_ordinal=0;
    TouchKind kind=TouchKind::pass;
    unsigned player=0;
    std::string action;
    bool visible=true, enabled=true;
    TouchSpace geometry;
    std::vector<TouchSpace> clips;
    double radius=0, deadzone=0;
};
struct TouchViewport {
    unsigned player=0;
    TouchSpace geometry;
    CameraView camera;
    // 取自已实际绘制渲染帧的 height0 平面逆投影（逻辑像素→作者坐标）；存在时优先于 camera。
    std::optional<engine::Affine2D> plane_from_local;
};
struct TouchFrame {
    std::string world;
    std::uint64_t surface_generation=0, frame_id=0;
    std::vector<TouchViewport> viewports;
    // 实际绘制顺序，paint_ordinal 严格递增。输入端只逆向查找。
    std::vector<TouchItem> items;
};
enum class TouchPhase { down, move, up, cancel };
struct TouchPointer {
    std::uint64_t surface_generation=0, pointer_id=0, down_serial=0, sequence=0;
    TouchPhase phase=TouchPhase::down;
    engine::Vec2 point;
};
class TouchRouter {
public:
    void present(TouchFrame frame, InputRouter& input, std::uint64_t& order);
    void pointer(const TouchPointer& event, InputRouter& input, std::uint64_t& order);
    // 一个真实接触批：全部事件在候选副本上求值，任一事件失败则整批不提交。
    void pointers(const std::vector<TouchPointer>& events, InputRouter& input, std::uint64_t& order);
    void cancel(InputRouter& input);
    void cancel(std::uint64_t surface_generation, InputRouter& input);
private:
    struct Contact {
        std::uint64_t down=0, sequence=0;
        engine::Vec2 point;
        // 无所有者的已消费触点不会在同一手势中重新命中。
        std::optional<std::size_t> item;
        std::optional<unsigned> viewport;
    };
    struct Output {
        unsigned player=0;
        std::string base, action;
        bool pair=false, position=false;
        double x=0,y=0;
        bool operator==(const Output&) const = default;
    };
    std::shared_ptr<const TouchFrame> frame_;
    std::map<std::uint64_t, Contact> contacts_;
    std::map<std::string, Output> published_;
    std::array<std::optional<engine::Vec2>,8> last_position_{};
    // 私有宿主桥在每一代 surface 的 down 按接收顺序统一分配 serial，系统 pointerId 可复用。
    std::uint64_t last_down_=0;
    // next 是调用方持有的事务副本；失败时由调用方丢弃副本，不触碰已发布输入。
    void apply(const TouchPointer& event, InputRouter& next, std::uint64_t& sequence);
    void publish(InputRouter& next, std::uint64_t& sequence, std::optional<std::uint64_t> moved={});
};
}
