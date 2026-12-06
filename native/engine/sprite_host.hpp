// 每个世界拥有独立的宿主资源与回执。每次最多有一个未完成的图形请求。
#pragma once
#include "engine/runner.hpp"
namespace gg::runtime {
class SpriteHost {
    enum class Phase { describe, configure, load, draw, lost, released };
    Phase phase_=Phase::describe;
    std::string epoch_,runtime_,artifact_,method_,request_;
    Json logical_,expected_frame_;
    struct Texture {std::string key; std::uint64_t bytes; unsigned side;};
    std::vector<Texture> textures_;
    std::size_t next_=0;
    std::uint64_t next_frame_=0,last_event_=0;
    std::optional<std::uint64_t> generation_;
    unsigned max_pixels_=0;
    std::optional<std::pair<std::uint64_t,double>> sampled_;
    bool presented_=false;
    std::function<std::string()> new_id_;
    std::function<void(const Json&)> send_;
    void send(const std::string&,Json);
public:
    SpriteHost(std::string epoch,std::string runtime,std::string artifact,const Json& bundle,
        std::function<std::string()> new_id,std::function<void(const Json&)> send);
    void pump(const WorldRunner& world,double alpha);
    bool accepts(const Json& packet)const;
    void complete(const Json& packet);
    void release();
    bool ready()const{return presented_;}
    bool pending()const{return !request_.empty() || (!presented_ && phase_!=Phase::lost && phase_!=Phase::released);}
    static void validate_packet(const Json& packet);
};
}
