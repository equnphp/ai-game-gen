// CPU 生成一个完整的 Quad80 帧后才交给图形宿主；断点中的候选世界由调用方隔离。
#include "engine/sprite_frame.hpp"
#include "engine/camera.hpp"
#include <algorithm>
#include <bit>
#include <cmath>
#include <limits>
#include <tuple>

namespace gg::runtime {
namespace {
using engine::Vec2;
using Corners=std::array<Vec2,4>;
constexpr std::size_t max_quads=8192;
constexpr std::size_t record_bytes=80;

CameraView camera_for(const SpriteScene& layout,const SceneWorld& world,double alpha,
    const std::vector<engine::Affine2D>& matrices) {
    require(layout.viewport_width>0 && layout.viewport_width<=16384 &&
        layout.viewport_height>0 && layout.viewport_height<=16384 &&
        std::isfinite(layout.zoom) && layout.zoom>0,"CAMERA_INVALID");
    const auto& pose=matrices.at(world.matrix_index(layout.camera_entity));
    // 祖先的非法姿态可能被子节点抵消；逐级检查，再从最终姿态取旋转。
    auto id=layout.camera_entity;
    while(!id.empty()) {
        const auto& state=world.entity(id);
        const auto sx=std::lerp(state.previous_transform.scale.x,state.transform.scale.x,alpha);
        const auto sy=std::lerp(state.previous_transform.scale.y,state.transform.scale.y,alpha);
        require(sx>0 && sx==sy,"CAMERA_TRANSFORM_UNSUPPORTED");
        const auto& m=matrices.at(world.matrix_index(id));
        const auto scale=std::hypot(m.a,m.b);
        const auto tolerance=scale*1e-9;
        require(std::isfinite(scale) && scale>0 && std::abs(m.d-m.a)<=tolerance &&
            std::abs(m.c+m.b)<=tolerance,"CAMERA_TRANSFORM_UNSUPPORTED");
        id=state.definition.parent_id;
    }
    CameraView camera;
    camera.position={pose.tx,pose.ty};
    camera.viewport={double(layout.viewport_width),double(layout.viewport_height)};
    camera.zoom=layout.zoom;
    camera.rotation_radians=std::atan2(pose.b,pose.a);
    return camera;
}

bool separated(const Corners& quad,const Corners& viewport,Vec2 axis) {
    auto interval=[axis](const Corners& points) {
        auto lo=engine::dot(points[0],axis);
        auto hi=lo;
        for(const auto point:points) {
            const auto n=engine::dot(point,axis);
            lo=std::min(lo,n);
            hi=std::max(hi,n);
        }
        return std::pair{lo,hi};
    };
    const auto [left,right]=interval(quad);
    const auto [begin,end]=interval(viewport);
    return right<=begin || end<=left;
}

bool visible(const Corners& quad,const CameraView& camera) {
    // 用最终 f32 顶点判断，避免舍入后实际退化的精灵占用绘制顺序和预算。
    if(engine::cross(quad[1]-quad[0],quad[2]-quad[0])==0 &&
        engine::cross(quad[2]-quad[0],quad[3]-quad[0])==0)return false;
    const auto size=camera.viewport;
    const Corners viewport{{{0,0},{size.x,0},size,{0,size.y}}};
    if(separated(quad,viewport,{1,0}) || separated(quad,viewport,{0,1}))return false;
    for(std::size_t i=0;i<quad.size();++i) {
        const auto side=quad[(i+1)%quad.size()]-quad[i];
        if((side.x!=0 || side.y!=0) && separated(quad,viewport,{-side.y,side.x}))return false;
    }
    return true;
}

Corners projected(const SpriteDraw& draw,const CameraView& camera,const EntityState& state,
    const engine::Affine2D& matrix) {
    require(engine::finite(draw.size) && draw.size.x>0 && draw.size.y>0 &&
        engine::finite(draw.anchor),"RENDER_BINDING_INVALID");
    const auto x=-draw.anchor.x*draw.size.x,y=-draw.anchor.y*draw.size.y;
    const auto right=(1-draw.anchor.x)*draw.size.x,bottom=(1-draw.anchor.y)*draw.size.y;
    Corners corners{{{x,y},{right,y},{right,bottom},{x,bottom}}};
    for(auto& corner:corners) {
        const auto p=camera.project(matrix.point(corner),state.height(),state.definition.visual_offset);
        constexpr auto limit=std::numeric_limits<float>::max();
        require(std::abs(p.x)<=limit && std::abs(p.y)<=limit,"RENDER_VERTEX_RANGE");
        corner={static_cast<float>(p.x),static_cast<float>(p.y)};
    }
    return corners;
}

void append_le(std::string& bytes,std::uint32_t value,unsigned count) {
    for(unsigned i=0;i<count;++i)bytes.push_back(static_cast<char>((value>>(i*8))&0xff));
}

std::string to_base64(std::string_view bytes) {
    constexpr std::string_view alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string encoded;
    encoded.reserve(4*((bytes.size()+2)/3));
    for(std::size_t i=0;i<bytes.size();i+=3) {
        const auto remaining=bytes.size()-i;
        auto bits=std::uint32_t(static_cast<unsigned char>(bytes[i]))<<16;
        if(remaining>1)bits|=std::uint32_t(static_cast<unsigned char>(bytes[i+1]))<<8;
        if(remaining>2)bits|=static_cast<unsigned char>(bytes[i+2]);
        encoded.push_back(alphabet[bits>>18]);
        encoded.push_back(alphabet[(bits>>12)&63]);
        encoded.push_back(remaining>1?alphabet[(bits>>6)&63]:'=');
        encoded.push_back(remaining>2?alphabet[bits&63]:'=');
    }
    return encoded;
}

// tint 取已提交场景里的动画覆盖，没有覆盖时用静态绑定的颜色。
void append_quad(std::string& bytes,const SpriteDraw& draw,const std::array<std::uint8_t,4>& tint,const Corners& corners,std::uint32_t ordinal) {
    static_assert(sizeof(float)==4 && std::numeric_limits<float>::is_iec559);
    append_le(bytes,draw.texture_index,2);
    append_le(bytes,0,2);
    append_le(bytes,ordinal,4);
    for(std::size_t i=0;i<corners.size();++i) {
        const auto uv=draw.uv[i];
        require(uv.x>=0 && uv.x<=1 && uv.y>=0 && uv.y<=1,"RENDER_UV_RANGE");
        for(const double n:{corners[i].x,corners[i].y,draw.flip_x?1-uv.x:uv.x,draw.flip_y?1-uv.y:uv.y})
            append_le(bytes,std::bit_cast<std::uint32_t>(static_cast<float>(n)),4);
    }
    for(const auto channel:tint)bytes.push_back(static_cast<char>(channel));
    append_le(bytes,0,4);
}
}

SpriteFrame render_sprite_frame(const SpriteScene& layout,const SceneWorld& world,double alpha,
    std::uint64_t tick,std::uint64_t frame_id,std::uint64_t context_generation) {
    require(layout.textures.size()<=2048,"RENDER_TEXTURE_LIMIT");
    const auto matrices=world.interpolated_matrices(alpha);
    const auto camera=camera_for(layout,world,alpha,matrices);
    struct VisibleDraw {const SpriteDraw* draw; Corners corners;};
    std::vector<VisibleDraw> visible_draws;
    for(const auto& draw:layout.draws) {
        require(draw.texture_index<layout.textures.size(),"RENDER_TEXTURE_MISSING");
        auto corners=projected(draw,camera,world.entity(draw.entity),matrices.at(world.matrix_index(draw.entity)));
        if(!visible(corners,camera))continue;
        require(visible_draws.size()<max_quads,"RENDER_QUAD_LIMIT");
        visible_draws.push_back({&draw,corners});
    }
    auto key=[](const SpriteDraw& d){return std::tie(d.layer,d.order,d.schedule_ordinal,d.component);};
    std::sort(visible_draws.begin(),visible_draws.end(),[&](const auto& a,const auto& b){return key(*a.draw)<key(*b.draw);});
    SpriteFrame frame;
    frame.sources.reserve(visible_draws.size());
    std::string bytes;
    bytes.reserve(visible_draws.size()*record_bytes);
    for(const auto& item:visible_draws) {
        const auto& overrides=world.entity(item.draw->entity).sprite_tints;
        auto color=overrides.find(item.draw->component);
        if(color==overrides.end())color=overrides.find("");
        append_quad(bytes,*item.draw,color==overrides.end()?item.draw->tint:color->second,
                    item.corners,static_cast<std::uint32_t>(frame.sources.size()));
        frame.sources.emplace_back(item.draw->entity,item.draw->component);
    }
    // 正交反投影的方向系数不依赖相机平移，大世界坐标下也避免两次加减原点损失精度。
    const auto origin=camera.unproject({0,0});
    const auto a=std::cos(camera.rotation_radians)/camera.zoom,b=std::sin(camera.rotation_radians)/camera.zoom;
    require(std::isfinite(a) && std::isfinite(b),"CAMERA_NON_FINITE");
    frame.payload={{"frameId",std::to_string(frame_id)},{"tick",std::to_string(tick)},{"alpha",alpha},
        {"targetId","main"},{"contextGeneration",std::to_string(context_generation)},
        {"logicalSize",{{"width",layout.viewport_width},{"height",layout.viewport_height}}},
        {"clearColor",layout.clear_color},{"textures",layout.textures},
        {"clips",Json::array({{{"x",0},{"y",0},{"width",layout.viewport_width},{"height",layout.viewport_height}}})},
        {"inputPlaneFromViewport",{{"a",a},{"b",b},{"c",-b},{"d",a},{"tx",origin.x},{"ty",origin.y}}},
        {"geometry",{{"format","gg-quad80-le-1"},{"quadCount",frame.sources.size()},{"decodedBytes",bytes.size()},
            {"sha256",hash(bytes)},{"base64",to_base64(bytes)}}}};
    return frame;
}
}
