#include "engine/touch.hpp"
#include <algorithm>
#include <cmath>
#include <numbers>
#include <numeric>

namespace gg::runtime {
namespace {
bool usable(const TouchSpace& space) {
    const auto& box=space.bounds;
    return engine::finite(box.minimum) && engine::finite(box.maximum) &&
        box.minimum.x<box.maximum.x && box.minimum.y<box.maximum.y &&
        space.surface_to_local && space.surface_to_local->inverse(0).has_value();
}
bool interactive(TouchKind kind) {
    return kind==TouchKind::button || kind==TouchKind::stick || kind==TouchKind::dpad;
}
bool available(const TouchItem& item) {
    if(!item.visible || !item.enabled || !usable(item.geometry) ||
        !std::ranges::all_of(item.clips,usable)) return false;
    if(item.kind==TouchKind::stick || item.kind==TouchKind::dpad)
        return std::isfinite(item.radius) && item.radius>0 && std::isfinite(item.deadzone) &&
            item.deadzone>=0 && item.deadzone<1;
    return true;
}
engine::Vec2 axes(const TouchItem& item, engine::Vec2 point) {
    const auto p=item.geometry.surface_to_local->point(point);
    const auto& box=item.geometry.bounds;
    const auto dx=p.x-std::midpoint(box.minimum.x,box.maximum.x);
    const auto dy=p.y-std::midpoint(box.minimum.y,box.maximum.y);
    const auto distance=std::hypot(dx,dy);
    require(std::isfinite(distance),"TOUCH_GEOMETRY_INVALID");
    const auto radius=distance/item.radius;
    if(radius<=item.deadzone || distance==0) return {};
    if(item.kind==TouchKind::stick) {
        const auto amplitude=(std::min(radius,1.)-item.deadzone)/(1.-item.deadzone);
        return {dx/distance*amplitude,dy/distance*amplitude};
    }
    constexpr double boundary=std::numbers::sqrt2-1.;
    const auto x=std::abs(dx), y=std::abs(dy);
    if(y<boundary*x) return {std::copysign(1.,dx),0};
    if(x<boundary*y) return {0,std::copysign(1.,dy)};
    return {std::copysign(1./std::numbers::sqrt2,dx),std::copysign(1./std::numbers::sqrt2,dy)};
}
auto identity(const TouchItem& item) {
    return std::tie(item.root,item.node,item.control,item.generation,item.player,item.action,item.kind);
}
}

bool TouchSpace::contains(engine::Vec2 surface) const {
    if(!usable(*this)) return false;
    const auto p=surface_to_local->point(surface);
    return p.x>=bounds.minimum.x && p.y>=bounds.minimum.y && p.x<bounds.maximum.x && p.y<bounds.maximum.y;
}

void TouchRouter::present(TouchFrame frame,InputRouter& input,std::uint64_t& order) {
    require(!frame.world.empty() && frame.surface_generation>0 && frame.frame_id>0,"TOUCH_FRAME_INVALID");
    if(frame_) {
        require(frame.world==frame_->world,"TOUCH_WORLD_MISMATCH");
        if(frame.surface_generation<frame_->surface_generation ||
            (frame.surface_generation==frame_->surface_generation && frame.frame_id<=frame_->frame_id)) return;
    }
    std::set<unsigned> players, usable_viewports;
    for(const auto& view:frame.viewports) {
        require(view.player<8 && players.insert(view.player).second,"TOUCH_VIEWPORT_INVALID");
        if(usable(view.geometry)) usable_viewports.insert(view.player);
        if(view.plane_from_local) {
            // 已绘制帧给出的平面必须有限且可逆，否则该视口不能产生玩法平面坐标。
            require(engine::finite(view.plane_from_local->point({})) &&
                view.plane_from_local->inverse(0).has_value(),"TOUCH_FRAME_INVALID");
        } else view.camera.unproject({});  // 相机本身必须已能反投影到玩法平面。
    }
    std::set<std::pair<std::string,std::string>> bindings;
    for(std::size_t i=0;i<frame.items.size();++i) {
        const auto& item=frame.items[i];
        require(!i || frame.items[i-1].paint_ordinal<item.paint_ordinal,"TOUCH_PAINT_ORDER_INVALID");
        if(!interactive(item.kind)) continue;
        require(!item.root.empty() && !item.node.empty() && !item.control.empty() && item.generation>0 &&
            item.player<8 && uuid(item.action) && bindings.emplace(item.root,item.node).second,"TOUCH_BINDING_INVALID");
    }
    auto candidate=*this;
    if(!frame_ || frame_->surface_generation!=frame.surface_generation) {
        candidate.contacts_.clear(); candidate.last_down_=0; candidate.last_position_={};
    } else {
        // 同代重排只移动捕获索引。原控件消失或改绑时撤掉输出，旧手指不能接管新对象。
        for(auto& [id,contact]:candidate.contacts_) {
            if(contact.item) {
                const auto& old=frame_->items[*contact.item];
                auto found=std::ranges::find_if(frame.items,[&](const auto& item){
                    return identity(item)==identity(old) && available(item);
                });
                if(found==frame.items.end()) contact.item.reset();
                else contact.item=static_cast<std::size_t>(found-frame.items.begin());
            }
            if(contact.viewport && !usable_viewports.contains(*contact.viewport)) contact.viewport.reset();
        }
        for(unsigned p=0;p<8;++p) if(!usable_viewports.contains(p)) candidate.last_position_[p].reset();
    }
    candidate.frame_=std::make_shared<TouchFrame>(std::move(frame));
    auto next=input;
    candidate.publish(next,order);
    input=std::move(next);
    *this=std::move(candidate);
}

void TouchRouter::pointer(const TouchPointer& event,InputRouter& input,std::uint64_t& order) {
    auto candidate=*this;auto next=input;auto sequence=order;
    candidate.apply(event,next,sequence);
    input=std::move(next);order=sequence;*this=std::move(candidate);
}
void TouchRouter::pointers(const std::vector<TouchPointer>& events,InputRouter& input,std::uint64_t& order) {
    // 整批共用一份候选路由与输入副本；中途失败时两份副本一起丢弃，已发布输入保持原样。
    auto candidate=*this;auto next=input;auto sequence=order;
    for(const auto& event:events) candidate.apply(event,next,sequence);
    input=std::move(next);order=sequence;*this=std::move(candidate);
}
void TouchRouter::apply(const TouchPointer& event,InputRouter& next,std::uint64_t& sequence) {
    if(!frame_ || frame_->surface_generation!=event.surface_generation) return;
    const auto found=contacts_.find(event.pointer_id);
    if(event.phase==TouchPhase::down) {
        if(!event.down_serial || event.down_serial<=last_down_) return;
    } else if(found==contacts_.end() || found->second.down!=event.down_serial ||
              event.sequence<=found->second.sequence) return;
    const bool ends=event.phase==TouchPhase::up || event.phase==TouchPhase::cancel;
    if(!ends) require(engine::finite(event.point),"TOUCH_POSITION_INVALID");
    auto candidate=*this;
    if(event.phase==TouchPhase::down) {
        candidate.last_down_=event.down_serial;
        // pointerId 复用先释放它的旧所有者；黑边、装饰或已占控件不产生额外动作。
        candidate.contacts_.erase(event.pointer_id);
        Contact contact{event.down_serial,event.sequence,event.point,{},{}};
        bool consumed=false;
        for(std::size_t n=frame_->items.size();n>0;--n) {
            const auto& item=frame_->items[n-1];
            if(item.kind==TouchKind::pass || !available(item) || !item.geometry.contains(event.point) ||
                !std::ranges::all_of(item.clips,[&](const auto& clip){ return clip.contains(event.point); })) continue;
            consumed=true;
            if(interactive(item.kind) && std::ranges::none_of(candidate.contacts_,[&](const auto& entry){
                return entry.second.item==n-1;
            })) contact.item=n-1;
            break;
        }
        if(!consumed) {
            for(auto v=frame_->viewports.rbegin();v!=frame_->viewports.rend();++v)
                if(v->geometry.contains(event.point)) { contact.viewport=v->player; break; }
        }
        // 没有所有者的手指，后续 move/up 依其 down 序列自然被忽略。
        if(contact.item || contact.viewport) candidate.contacts_.emplace(event.pointer_id,std::move(contact));
    } else if(ends) {
        candidate.contacts_.erase(event.pointer_id);
    } else {
        auto& contact=candidate.contacts_.at(event.pointer_id);
        contact.point=event.point;
        contact.sequence=event.sequence;
    }
    candidate.publish(next,sequence,ends?std::nullopt:std::optional(event.pointer_id));
    *this=std::move(candidate);
}

void TouchRouter::publish(InputRouter& next,std::uint64_t& sequence,std::optional<std::uint64_t> moved) {
    std::map<std::string,Output> desired;
    std::array<const Contact*,8> primary{};
    for(const auto& [pointer,contact]:contacts_) {
        if(contact.viewport) {
            auto& first=primary[*contact.viewport];
            if(!first || first->down>contact.down) first=&contact;
        } else if(contact.item) {
            const auto& item=frame_->items[*contact.item];
            const auto name="gg.touch.control."+std::to_string(frame_->surface_generation)+"."+std::to_string(contact.down);
            if(item.kind==TouchKind::button) {
                desired[name]={item.player,"virtual/button/pressed",item.action,false,false,1,0};
            } else {
                auto v=axes(item,contact.point);
                desired[name]={item.player,item.kind==TouchKind::dpad?"virtual/dpad":"virtual/stick",item.action,true,false,v.x,v.y};
            }
        }
    }
    std::string refresh;
    for(const auto& view:frame_->viewports) {
        auto& position=last_position_[view.player];
        const auto prefix="gg.touch.primary."+std::to_string(view.player);
        if(const auto* first=primary[view.player];first && usable(view.geometry)) {
            const auto local=view.geometry.surface_to_local->point(first->point);
            // 已绘制帧给出的平面矩阵就是该帧真实相机的逆投影；没有时才使用相机参数。
            position=view.plane_from_local?view.plane_from_local->point(local):view.camera.unproject(local);
            require(engine::finite(*position),"TOUCH_POSITION_INVALID");
            desired[prefix+".press"]={view.player,"primary/pressed",{},false,false,1,0};
            if(moved && contacts_.contains(*moved) && first==&contacts_.at(*moved)) refresh=prefix+".position";
        }
        if(position) desired[prefix+".position"]={view.player,"primary/position",{},true,true,position->x,position->y};
    }
    // 只在输入变化时复制路由表；任何分量验证失败都不会提交半对轴或部分源释放。
    if(desired==published_ && refresh.empty()) return;
    for(const auto& [source,out]:published_)
        if(!desired.contains(source)) next.release_source(out.player,"touch",source,true);
    for(const auto& [source,out]:desired) {
        auto old=published_.find(source);
        if(old!=published_.end() && old->second==out && source!=refresh) continue;
        require(sequence<UINT64_MAX,"INPUT_SEQUENCE_EXHAUSTED");
        ++sequence;
        auto feed=[&](const std::string& control,double value) {
            next.feed({out.player,"touch",source,control,value,sequence,out.action,out.position,sequence},true);
        };
        if(out.pair) { feed(out.base+"/x",out.x); feed(out.base+"/y",out.y); }
        else feed(out.base,out.x);
    }
    published_=std::move(desired);
}

void TouchRouter::cancel(InputRouter& input) {
    for(const auto& [source,out]:published_) input.release_source(out.player,"touch",source,true);
    contacts_.clear(); published_.clear(); last_position_={};
}
void TouchRouter::cancel(std::uint64_t generation,InputRouter& input) {
    if(frame_ && frame_->surface_generation==generation) cancel(input);
}
}
