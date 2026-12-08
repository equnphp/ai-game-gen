// 宿主只能回报受检的描述、纹理和画帧结果；没有成功呈现过的目标不得进入 READY。
#include "engine/sprite_host.hpp"
#include "engine/catalog.hpp"
#include "engine/resource.hpp"
#include <algorithm>
namespace gg::runtime {
namespace {
void check_message(const Json& message,const char* group,const std::string& kind) {
    const auto& schema=contracts::sprite_host_schema();
    require(schema.at("$defs").at(group).contains(kind),"HOST_METHOD_UNSUPPORTED");
    schema_check_definition(message,schema,std::string("/$defs/")+group+"/"+kind);
}
}
SpriteHost::SpriteHost(std::string epoch,std::string runtime,std::string artifact,const Json& bundle,
    std::function<std::string()> new_id,std::function<void(const Json&)> send)
    :epoch_(std::move(epoch)),runtime_(std::move(runtime)),artifact_(std::move(artifact)),
     new_id_(std::move(new_id)),send_(std::move(send)) {
    const auto& scene=bundle.at("scene");
    const auto& cam=scene.at("activeCamera");
    logical_=scene.at("entities").at(text(cam.at("entityId"))).at("components").at(text(cam.at("componentId"))).at("data").at("viewport");
    for(const auto& entry:bundle.at("render").at("textures")) {
        const auto& level=entry.at("descriptor").at("levels").at(0);
        textures_.push_back({text(entry.at("textureKey")),runtime_u64(level.at("block").at("bytes")),
            std::max(level.at("size").at("width").get<unsigned>(),level.at("size").at("height").get<unsigned>())});
    }
}
void SpriteHost::send(const std::string& method,Json params) {
    auto id=new_id_();require(uuid(id),"RNG_UNAVAILABLE");
    Json message={{"protocolVersion","1.1"},{"epoch",epoch_},{"runtimeId",runtime_},{"requestId",id},
        {"method",method},{"params",std::move(params)}};
    check_message(message,"requests",method);
    request_=std::move(id);method_=method;send_(message);
}
void SpriteHost::pump(const WorldRunner& world,double alpha) {
    if(!request_.empty())return;
    switch(phase_) {
    case Phase::describe:send("host.describe",Json::object());return;
    case Phase::configure:
        send("render.target.configure",{{"targetId","main"},{"logicalSize",logical_},{"letterboxColor","#000000ff"},{"resolutionScale",1}});return;
    case Phase::load:
        if(next_<textures_.size()){
            send("render.texture.load",{{"artifactId",artifact_},{"textureKey",textures_[next_].key}});return;
        }
        phase_=Phase::draw;
        [[fallthrough]];
    case Phase::draw: {
        const auto sample=std::pair{world.next_tick(),alpha};
        if(sampled_==sample)return;
        require(next_frame_<UINT64_MAX,"RENDER_FRAME_EXHAUSTED");
        auto frame=world.sprite_frame(alpha,++next_frame_,generation_.value());
        const auto& payload=frame.payload;
        expected_frame_={{"id",payload.at("frameId")},{"hash",payload.at("geometry").at("sha256")},
            {"count",payload.at("geometry").at("quadCount")}};
        // 留存本帧的逻辑尺寸与 height0 平面逆投影；宿主回执 submitted 后才成为可命中的已绘制帧。
        const auto& plane=payload.at("inputPlaneFromViewport");const auto& logical=payload.at("logicalSize");
        sent_frame_=DrawnFrame{next_frame_,logical.at("width").get<double>(),logical.at("height").get<double>(),
            {plane.at("a").get<double>(),plane.at("b").get<double>(),plane.at("c").get<double>(),
             plane.at("d").get<double>(),plane.at("tx").get<double>(),plane.at("ty").get<double>()}};
        sampled_=sample;send("render.frame.submit",std::move(frame.payload));return;
    }
    default:return;
    }
}
void SpriteHost::validate_packet(const Json& p) {
    if(p.contains("event"))check_message(p,"events",text(p.at("event")));
    else check_message(p,"replies",text(p.at("method")));
}
bool SpriteHost::accepts(const Json& p)const {
    if(!p.is_object() || p.value("protocolVersion","")!="1.1" || p.value("epoch","")!=epoch_ ||
       p.value("runtimeId","")!=runtime_)return false;
    if(!p.contains("event"))return !request_.empty() && p.value("requestId","")==request_ && p.value("method","")==method_;
    if(phase_==Phase::released || runtime_u64(p.at("eventSeq"))<=last_event_)return false;
    const auto gen=runtime_u64(p.at("data").at("contextGeneration"));
    if(p.at("event")=="render.context_restored")return phase_==Phase::lost && generation_ && gen>*generation_;
    return phase_!=Phase::lost && (!generation_ || gen==*generation_);
}
void SpriteHost::complete(const Json& p) {
    require(accepts(p),"HOST_REPLY_STALE");validate_packet(p);
    if(p.contains("event")){
        last_event_=runtime_u64(p.at("eventSeq"));generation_=runtime_u64(p.at("data").at("contextGeneration"));
        // 作废旧请求与采样。重建后必须重新配置、上传和呈现，再由用户恢复固定步。
        request_.clear();sampled_.reset();presented_=false;next_=0;sent_frame_.reset();drawn_.reset();
        phase_=p.at("event")=="render.context_lost"?Phase::lost:Phase::describe;return;
    }
    request_.clear();
    if(phase_==Phase::released)return;
    if(!p.at("ok").get<bool>())throw Error(text(p.at("error").at("code")));
    const auto& data=p.at("data");
    if(phase_==Phase::describe) {
        const auto& caps=data.at("renderer");
        require(caps.at("backend")=="webgl1" && caps.at("fragmentHighp")==true,"RENDER_PROFILE_UNSUPPORTED");
        std::uint64_t bytes=0;
        for(const auto& t:textures_){
            require(t.side<=caps.at("maxTextureSize").get<unsigned>(),"RENDER_PROFILE_UNSUPPORTED");bytes+=t.bytes;
        }
        require(bytes<=runtime_u64(caps.at("textureBudgetBytes")),"RENDER_TEXTURE_LIMIT");
        max_pixels_=caps.at("maxBackbufferPixels").get<unsigned>();
        const auto gen=runtime_u64(caps.at("contextGeneration"));
        require(!generation_ || *generation_==gen,"RENDER_CONTEXT_STALE");
        generation_=gen;phase_=Phase::configure;return;
    }
    require(runtime_u64(data.at("contextGeneration"))==*generation_,"RENDER_CONTEXT_STALE");
    if(phase_==Phase::configure) {
        const auto& back=data.at("backbufferSize");const auto& v=data.at("viewportPixels");
        const auto w=back.at("width").get<unsigned>(),h=back.at("height").get<unsigned>();
        const auto x=v.at("x").get<double>(),y=v.at("y").get<double>();
        const auto vw=v.at("width").get<double>(),vh=v.at("height").get<double>();
        require(std::uint64_t(w)*h<=max_pixels_ && x>=0 && y>=0 && vw>0 && vh>0 &&
            x+vw<=w && y+vh<=h && data.at("cssSize").at("x")>0 && data.at("cssSize").at("y")>0,
            "RENDER_TARGET_INVALID");
        phase_=Phase::load;return;
    }
    if(phase_==Phase::load) {
        const auto& t=textures_.at(next_);
        require(data.at("textureKey")==t.key && runtime_u64(data.at("allocationBytes"))==t.bytes,
            "RENDER_TEXTURE_KEY_MISMATCH");
        ++next_;return;
    }
    require(phase_==Phase::draw && data.at("frameId")==expected_frame_.at("id") &&
        data.at("geometryHash")==expected_frame_.at("hash") && data.at("quadCount")==expected_frame_.at("count") &&
        data.at("batchCount")<=data.at("quadCount"),"RENDER_FRAME_RECEIPT_INVALID");
    if(data.at("status")=="submitted"){presented_=true;drawn_=std::move(sent_frame_);}
    else {sampled_.reset();sent_frame_.reset();}
}
void SpriteHost::release() {
    if(phase_==Phase::released)return;
    phase_=Phase::released;presented_=false;request_.clear();sent_frame_.reset();drawn_.reset();
    send("host.runtime.release",Json::object());
}
}
