// WASM Module单actor、单结果槽；pump不覆盖RPC回复，完成回调只排队且禁止重入。
#include "game/game_runtime_v1_1.h"
#include "game/identity.hpp"
#include "engine/port.hpp"
#include "engine/catalog.hpp"
#include "engine/sprite_host.hpp"
#include "game-build.hpp"
#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <cmath>
#include <iterator>
#include <set>
#include <string_view>
namespace {
using gg::Json;
struct Packet {std::string id,bytes;};
struct State {
    bool busy=false,failed=false,sent=false;
    std::map<void*,std::uint32_t> owned;
    std::size_t owned_bytes=0,queued_bytes=0;
    std::deque<Packet> completed;
    std::set<std::string> queued;
    std::string result;
    std::unique_ptr<gg::runtime::RuntimePort> runtime;
    bool has_frame=false,has_time=false;
    std::uint64_t last_frame=0;
    double last_frame_time=0,last_observed_time=0;
    double last_lifecycle_time=-1;
    std::uint32_t last_maximum=0,flags=0,last_lifecycle=0;
    std::int32_t last_result=0;
};
State& state(){static State value;return value;}
struct Guard {State& state;explicit Guard(State& value):state(value){state.busy=true;}~Guard(){state.busy=false;}};
bool allocation(State& value,const void* pointer,std::uint32_t bytes) {
    const auto found=value.owned.find(const_cast<void*>(pointer));return pointer && found!=value.owned.end() && bytes<=found->second;
}
void fail(State& value)noexcept {
    value.failed=true;value.flags|=4;value.runtime.reset();value.completed.clear();value.queued.clear();value.queued_bytes=0;
}
gg::runtime::RuntimePort& runtime(State& value) {
    if(!value.runtime) {
        gg::runtime::PortConfig config{gg::game::identity_uuid(),gg::game::profile_id,gg::game::profile_hash,gg::game::runtime_build,"wasm",gg::game::development,
            gg::game::identity_uuid,[&value](const Json& request){const auto bytes=request.dump();gg::require(bytes.size()<=2097152,"LIMIT_EXCEEDED");value.sent=true;gg_host_bridge(bytes.data(),static_cast<uint32_t>(bytes.size()));}};
        value.runtime=std::make_unique<gg::runtime::RuntimePort>(std::move(config));
    }
    return *value.runtime;
}
// GG_GAME_WEBAUDIO_PCM 新档的 Host IO 音频方法集与事件集；资源 reply 仍是 1.0 原通道，不在此核验。
constexpr std::string_view audio_methods[]={"host.describe","audio.buffer.load","audio.buffer.release",
    "audio.voice.start","audio.voice.pause","audio.voice.resume","audio.voice.stop","host.runtime.release"};
constexpr std::string_view audio_events[]={"audio.unlocked","audio.voice_observed"};
bool audio_method_known(const std::string& method) {
    return std::find(std::begin(audio_methods),std::end(audio_methods),std::string_view(method))!=std::end(audio_methods);
}
bool audio_event_known(const std::string& event) {
    return std::find(std::begin(audio_events),std::end(audio_events),std::string_view(event))!=std::end(audio_events);
}
// 音频 dispatcher 的信封核验：回执按方法集，事件按已登记事件集；活动匹配由端口在排队时完成。
void validate_audio_envelope(const Json& packet) {
    gg::require(packet.value("protocolVersion","")=="1.1","HOST_METHOD_UNSUPPORTED");
    gg::require(gg::uuid(gg::text(packet.at("epoch"))) && gg::uuid(gg::text(packet.at("runtimeId"))),"HOST_METHOD_UNSUPPORTED");
    if(packet.contains("event")) {
        gg::require(packet.at("event").is_string() && audio_event_known(gg::text(packet.at("event"))),"HOST_METHOD_UNSUPPORTED");
        gg::require(packet.contains("eventSeq") && packet.at("eventSeq").is_string(),"HOST_METHOD_UNSUPPORTED");
        gg::require(packet.contains("data"),"HOST_METHOD_UNSUPPORTED");
        return;
    }
    gg::require(packet.contains("requestId") && gg::uuid(gg::text(packet.at("requestId"))),"HOST_METHOD_UNSUPPORTED");
    gg::require(packet.contains("method") && audio_method_known(gg::text(packet.at("method"))),"HOST_METHOD_UNSUPPORTED");
    gg::require(packet.contains("ok"),"HOST_METHOD_UNSUPPORTED");
    gg::require(packet.at("ok").get<bool>()?packet.contains("data"):
        (packet.contains("error") && packet.at("error").is_object()),"HOST_METHOD_UNSUPPORTED");
}
// 按冻结 Host IO 的音频分支核验，PNG 渲染仍走 SpriteHost 的独立投影。
void validate_audio_schema(const Json& packet) {
    const auto& schema=gg::contracts::audio_host_schema();
    const bool event=packet.contains("event");
    const std::string kind=gg::text(event?packet.at("event"):packet.at("method"));
    gg::schema_check_definition(packet,schema,
        std::string("/$defs/")+(event?"events":"replies")+"/"+kind);
}
}
uint32_t gg_game_abi_version(){return 0x00010001;}
void* gg_game_alloc(uint32_t bytes) {
    // 调用方存活分配严格沿profile的64项/16MiB，结果槽与完成队列另行计量。
    auto& value=state();if(value.busy || value.failed || bytes==0 || bytes>8388608 || value.owned.size()>=64 || bytes>16777216-value.owned_bytes)return nullptr;
    void* buffer=std::malloc(bytes);if(!buffer)return nullptr;
    try{value.owned.emplace(buffer,bytes);value.owned_bytes+=bytes;return buffer;}catch(...){std::free(buffer);return nullptr;}
}
void gg_game_free(void* pointer) {
    if(!pointer)return;auto& value=state();if(value.busy)return;const auto found=value.owned.find(pointer);
    if(found==value.owned.end()){fail(value);return;}value.owned_bytes-=found->second;value.owned.erase(found);std::free(pointer);
}
int32_t gg_game_submit(const void* bytes,uint32_t size) {
    auto& value=state();if(value.busy)return -9;if(value.failed)return -3;
    if(size==0 || size>2097152 || !allocation(value,bytes,size))return -1;if(!value.result.empty())return -2;Guard guard(value);
    try {
        // 在业务动作之前预留最大槽，后续赋值不会因8MiB回复再申请内存。
        value.result.reserve(8388608);auto result=runtime(value).submit({static_cast<const char*>(bytes),size});
        gg::require(result.size()<=8388608,"LIMIT_EXCEEDED");value.result=std::move(result);return 0;
    }catch(const std::bad_alloc&){fail(value);return -4;}
    catch(const gg::Error&){return -1;}
    catch(const Json::exception&){return -1;}
    catch(...){fail(value);return -3;}
}
uint32_t gg_game_result_size(){const auto& value=state();return value.busy?0:static_cast<uint32_t>(value.result.size());}
int32_t gg_game_result_copy(void* output,uint32_t capacity) {
    auto& value=state();if(value.busy)return -9;
    if(value.result.empty() || capacity<value.result.size() || !allocation(value,output,capacity))return -1;
    std::memcpy(output,value.result.data(),value.result.size());return static_cast<int32_t>(value.result.size());
}
void gg_game_result_release(){auto& value=state();if(!value.busy)value.result.clear();}
int32_t gg_game_complete(const void* utf8,uint32_t size) {
    auto& value=state();if(value.busy)return -9;if(value.failed)return -3;
    if(!allocation(value,utf8,size) || size==0 || size>2097152)return -1;
    if(value.completed.size()>=256 || size>8388608-value.queued_bytes)return -5;Guard guard(value);
    try {
        const std::string bytes(static_cast<const char*>(utf8),size);const auto packet=gg::parse(bytes);
        if(packet.value("protocolVersion","")=="1.1"){
            if(gg::game::webaudio_pcm()) {
                // 新档：实际音频 dispatcher，reply/event 按冻结 Host IO 分支核验；PNG 档维持 SpriteHost 校验器。
                validate_audio_envelope(packet);validate_audio_schema(packet);
            }else{
                // APK 主触点档与 PNG 档同走 SpriteHost 校验器；其它档位不接受 1.1 宿主回执。
                gg::require(gg::game::profile_id==std::string_view("gg-wasm32-graph1-sprite-png-dev-1") || gg::game::apk_main_touch(),
                    "HOST_METHOD_UNSUPPORTED");
                gg::runtime::SpriteHost::validate_packet(packet);
            }
        }else gg::schema_check_definition(packet,gg::contracts::runtime_resources(),"/$defs/result");
        if(!value.runtime || !value.runtime->accepts_completion(packet))return -1;
        // 事件序号属于单个 runtime，独立于请求 UUID；两者都只允许一次在途。
        const auto id=packet.contains("eventSeq")?gg::text(packet.at("runtimeId"))+"/"+gg::text(packet.at("eventSeq")):
            gg::text(packet.at("requestId"));if(value.queued.contains(id))return -1;
        value.queued.insert(id);try{value.completed.push_back({id,bytes});}catch(...){value.queued.erase(id);throw;}
        value.queued_bytes+=size;return 0;
    }catch(const std::bad_alloc&){fail(value);return -4;}
    catch(...){return -1;}
}
int32_t gg_game_pump(uint32_t low,uint32_t high,double now,uint32_t maximum) {
    auto& value=state();if(value.busy)return -9;if(value.failed)return -3;
    if(!std::isfinite(now) || now<0 || maximum>5)return -1;
    const auto frame=(static_cast<std::uint64_t>(high)<<32)|low;
    if(value.has_frame && frame==value.last_frame)return now==value.last_frame_time && maximum==value.last_maximum?value.last_result:-6;
    if(value.has_frame && frame<value.last_frame)return -7;if(value.has_time && now<value.last_observed_time)return -8;
    Guard guard(value);
    try {
        auto& port=runtime(value);const auto elapsed=value.has_time?now-value.last_observed_time:0;value.sent=false;
        std::size_t packets=0,bytes=0;
        while(!value.completed.empty() && packets<64 && value.completed.front().bytes.size()<=4194304-bytes) {
            auto packet=std::move(value.completed.front());value.completed.pop_front();value.queued.erase(packet.id);value.queued_bytes-=packet.bytes.size();
            bytes+=packet.bytes.size();++packets;auto parsed=gg::parse(packet.bytes);
            if(port.accepts_completion(parsed))port.resource_complete(parsed);
        }
        const auto result=port.advance(elapsed,maximum);gg::require(result<=maximum,"WORLD_INSTRUCTION_BUDGET");
        value.has_frame=true;value.has_time=true;value.last_frame=frame;value.last_frame_time=now;value.last_observed_time=now;value.last_maximum=maximum;value.last_result=result;
        value.flags=port.pending_flags() | (!value.completed.empty()?1U:0U) | (value.sent?8U:0U);return static_cast<int32_t>(result);
    }catch(const std::bad_alloc&){fail(value);return -4;}
    catch(const gg::Error&){fail(value);return -10;}
    catch(...){fail(value);return -3;}
}
uint32_t gg_game_pump_flags(){const auto& value=state();return value.flags | (value.failed?4U:0U);}
int32_t gg_game_lifecycle(uint32_t event,double now) {
    auto& value=state();if(value.busy)return -9;if(value.failed)return -3;
    if(event<1 || event>3 || !std::isfinite(now) || now<0)return -1;if(value.has_time && now<value.last_observed_time)return -8;
    Guard guard(value);
    try {
        if(event!=value.last_lifecycle || now!=value.last_lifecycle_time){if(value.runtime)value.runtime->lifecycle(event);value.last_lifecycle=event;value.last_lifecycle_time=now;}
        value.has_time=true;value.last_observed_time=now;return 0;
    }catch(const std::bad_alloc&){fail(value);return -4;}
    catch(...){fail(value);return -3;}
}

// 私有触控桥 gg-game-touch/1：报文只含运行实例、已绘制帧与表面几何，相机平面由端口取自该帧。
namespace {
bool touch_object(const Json& value,std::initializer_list<const char*> keys) {
    if(!value.is_object() || value.size()!=keys.size())return false;
    for(const auto* key:keys)if(!value.contains(key))return false;
    return true;
}
bool touch_number(const Json& value,double& out) {
    if(!value.is_number())return false;
    out=value.get<double>();return std::isfinite(out);
}
bool touch_affine(const Json& value,gg::engine::Affine2D& out) {
    if(!touch_object(value,{"a","b","c","d","tx","ty"}))return false;
    return touch_number(value.at("a"),out.a) && touch_number(value.at("b"),out.b) &&
        touch_number(value.at("c"),out.c) && touch_number(value.at("d"),out.d) &&
        touch_number(value.at("tx"),out.tx) && touch_number(value.at("ty"),out.ty);
}
// 触控报文被端口拒绝时只回传状态码：世界不进入失败，已提交固定步与输入保持原样。
int32_t touch_status(const gg::Error& error) {
    if(error.code=="RUNTIME_STATE_INVALID")return -2;
    if(error.code=="TOUCH_FRAME_NOT_DRAWN")return -5;
    if(error.code=="INVALID_U64")return -1;
    return -6;
}
// 触控入口统一分两段：报文解析与字段校验的任何失败都是 -1，不触碰运行时；
// 只有校验通过后对运行端口的调用才按状态码回传。内存分配失败置模块失败态并返回 -4。
template<class Parse, class Run> int32_t touch_call(const void* utf8, uint32_t size, Parse parse, Run run) {
    auto& value = state();
    if (value.busy) return -9;
    if (value.failed) return -3;
    if (!utf8 || !size || size > 262144 || !allocation(value, utf8, size)) return -1;
    Guard guard(value);
    try {
        std::optional<decltype(parse(std::declval<const Json&>()))> parsed;
        try {
            Json packet;
            try { packet = gg::parse(std::string(static_cast<const char*>(utf8), size)); }
            catch (const std::bad_alloc&) { throw; }
            catch (...) { return -1; }
            parsed.emplace(parse(packet));
        } catch (const std::bad_alloc&) { throw; }
        catch (...) { return -1; }
        return run(runtime(value), std::move(*parsed));
    } catch (const std::bad_alloc&) { fail(value); return -4; }
    catch (const gg::Error& error) { return touch_status(error); }
    catch (const Json::exception&) { return -1; }
    catch (...) { return -1; }
}
}
uint32_t gg_game_touch_bridge() { return 1; }

int32_t gg_game_touch_frame(const void* utf8, uint32_t size) {
    // 第一段只解析与校验：表面变换必须可逆且表面代次非零，否则触点无法落入已绘制帧的逻辑像素。
    return touch_call(utf8, size, [](const Json& packet) {
        gg::require(touch_object(packet, {"schema", "runtimeId", "frameId", "surfaceGeneration", "surfaceToLocal"}) &&
            packet.at("schema") == "gg-game-touch-frame/1" && gg::uuid(gg::text(packet.at("runtimeId"))), "INVALID_MESSAGE");
        const auto surface = gg::runtime::runtime_u64(packet.at("surfaceGeneration"));
        gg::engine::Affine2D local;
        gg::require(touch_affine(packet.at("surfaceToLocal"), local) && local.inverse(0).has_value() && surface, "INVALID_MESSAGE");
        return std::tuple{gg::text(packet.at("runtimeId")), gg::runtime::runtime_u64(packet.at("frameId")), surface, local};
    }, [](gg::runtime::RuntimePort& port, auto args) {
        port.present_touch_surface(std::get<0>(args), std::get<1>(args), std::get<2>(args), std::get<3>(args));
        return int32_t{0};
    });
}

int32_t gg_game_touch_pointers(const void* utf8, uint32_t size) {
    // 一个真实接触批：1–64 个事件，字段全部合法后才整批交给运行时。
    return touch_call(utf8, size, [](const Json& packet) {
        gg::require(touch_object(packet, {"schema", "runtimeId", "events"}) && packet.at("schema") == "gg-game-touch-pointers/1" &&
            gg::uuid(gg::text(packet.at("runtimeId"))), "INVALID_MESSAGE");
        const auto& events = packet.at("events");
        gg::require(events.is_array() && !events.empty() && events.size() <= 64, "INVALID_MESSAGE");
        std::vector<gg::runtime::TouchPointer> batch;
        for (const auto& row : events) {
            gg::require(touch_object(row, {"surfaceGeneration", "pointerId", "downSerial", "sequence", "phase", "x", "y"}),
                "INVALID_MESSAGE");
            const auto& phase = row.at("phase");
            gg::runtime::TouchPointer event;
            if (phase == "down") event.phase = gg::runtime::TouchPhase::down;
            else if (phase == "move") event.phase = gg::runtime::TouchPhase::move;
            else if (phase == "up") event.phase = gg::runtime::TouchPhase::up;
            else if (phase == "cancel") event.phase = gg::runtime::TouchPhase::cancel;
            else throw gg::Error("INVALID_MESSAGE");
            event.surface_generation = gg::runtime::runtime_u64(row.at("surfaceGeneration"));
            event.pointer_id = gg::runtime::runtime_u64(row.at("pointerId"));
            event.down_serial = gg::runtime::runtime_u64(row.at("downSerial"));
            event.sequence = gg::runtime::runtime_u64(row.at("sequence"));
            gg::require(touch_number(row.at("x"), event.point.x) && touch_number(row.at("y"), event.point.y) &&
                event.surface_generation && event.pointer_id && event.down_serial && event.sequence, "INVALID_MESSAGE");
            batch.push_back(event);
        }
        return std::pair{gg::text(packet.at("runtimeId")), std::move(batch)};
    }, [](gg::runtime::RuntimePort& port, auto args) {
        port.touch_pointers(args.first, std::move(args.second));
        return int32_t{0};
    });
}

int32_t gg_game_touch_cancel(const void* utf8, uint32_t size) {
    return touch_call(utf8, size, [](const Json& packet) {
        gg::require(touch_object(packet, {"schema", "runtimeId", "surfaceGeneration"}) &&
            packet.at("schema") == "gg-game-touch-cancel/1" && gg::uuid(gg::text(packet.at("runtimeId"))), "INVALID_MESSAGE");
        const auto surface = gg::runtime::runtime_u64(packet.at("surfaceGeneration"));
        gg::require(surface != 0, "INVALID_MESSAGE");
        return std::pair{gg::text(packet.at("runtimeId")), surface};
    }, [](gg::runtime::RuntimePort& port, auto args) {
        port.cancel_touch(args.first, args.second);
        return int32_t{0};
    });
}
