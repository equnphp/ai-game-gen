// 整段 WAV 首变体的开发驱动：独立字节槽 → 真实 cooker → Artifact → RuntimePort → 有回执的宿主。
// 只读取一个 WAV、它的已存元数据原字节和一个输出目录；不读取工程数据库。
// SnapshotReadPort 的正式来源接线、真实 WebAudio 或平台播放器不在此驱动内，回执只证明逻辑链路。
#include "engine/audio_wav.hpp"
#include "engine/audio_voices.hpp"
#include "engine/catalog.hpp"
#include "engine/port.hpp"
#include "platform/platform.hpp"
#include <algorithm>
#include <deque>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <map>
#include <set>

namespace {
using namespace gg;
using namespace gg::runtime;
namespace fs = std::filesystem;
constexpr auto profile = "gg-native-audio-pcm-dev-1";
constexpr auto registry = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
// 独立字节槽没有 Core 资产行，开发身份固定；正式来源由 SnapshotReadPort 接线时提供。
constexpr auto asset_id = "81100000-0000-4000-8000-0000000000a1";
constexpr auto version_id = "81100000-0000-4000-8000-0000000000a2";
constexpr auto entity_id = "81100000-0000-4000-8000-0000000000b1";
constexpr auto camera_id = "81100000-0000-4000-8000-0000000000b2";
constexpr auto source_id = "81100000-0000-4000-8000-0000000000b3";
constexpr auto scene_id = "81100000-0000-4000-8000-0000000000b4";
constexpr auto plane_id = "81100000-0000-4000-8000-0000000000b5";

std::string read(const fs::path& path, std::uintmax_t maximum) {
    require(fs::is_regular_file(path) && fs::file_size(path) <= maximum, "DEV_INPUT_INVALID");
    std::ifstream file(path, std::ios::binary);
    require(bool(file), "DEV_INPUT_OPEN");
    return {std::istreambuf_iterator<char>(file), {}};
}

void write(const fs::path& path, std::string_view bytes) {
    std::ofstream file(path, std::ios::binary);
    file.exceptions(std::ios::badbit | std::ios::failbit);
    file.write(bytes.data(), bytes.size());
}

Json xy(double x, double y) { return {{"x",x},{"y",y}}; }

// 断言失败时把快照拼进错误信息，便于在回执日志里定位首个不符的状态。
void check(bool condition, const std::string& detail) {
    // 诊断可能带对象与数组，截断上限放宽到足以放下一条完整诊断。
    if (!condition) throw Error(detail.substr(0, 900));
}

Json build_bundle(const WavCook& cook, const WavCookSource& source, std::string_view wav, bool loop,
    const std::string& build, const std::string& profile_hash) {
    Json blocks = Json::array();
    blocks.push_back({{"hash",source.blob_hash},{"bytes",std::to_string(wav.size())},
        {"mediaType","audio/wav"},{"purpose","asset"}});
    for (const auto& chunk : cook.descriptor.at("once").at("chunks"))
        blocks.push_back({{"hash",chunk.at("block").at("hash")},{"bytes",chunk.at("block").at("bytes")},
            {"mediaType","application/octet-stream"},{"purpose","audio_pcm"}});
    Json components = Json::object();
    components[camera_id] = {{"id",camera_id},{"schemaVersion",1},{"enabled",true},{"type","camera2d"},
        {"data",{{"followEntity",nullptr},{"main",true},{"projection","orthographic"},
                 {"viewport",{{"width",640},{"height",360}}},{"zoom",1}}}};
    components[source_id] = {{"id",source_id},{"schemaVersion",1},{"enabled",true},{"type","audio.source"},
        {"data",{{"clip",{{"kind","asset"},{"id",source.asset_id},{"type","audio"},{"scopeDocumentId",nullptr}}},
                 {"bus","master"},{"volume",0.8},{"loop",loop},{"playOnStart",true},{"spatial",false}}}};
    Json entities = Json::object();
    entities[entity_id] = {{"parentId",nullptr},{"scheduleOrdinal",0},
        {"transform",{{"x",0},{"y",0},{"rotationRadians",0},{"scaleX",1},{"scaleY",1}}},
        {"spatial",{{"planeId",plane_id},{"heightOffset",0},{"vertical",{{"min",0},{"max",0}}},
                    {"visualOffset",{{"x",0},{"y",0}}}}},
        {"components",components}};
    Json pairs = Json::array();
    for (unsigned a=0;a<32;++a) for (unsigned b=a;b<32;++b) pairs.push_back(std::to_string(a)+":"+std::to_string(b));
    Json buffers = Json::array(), sources = Json::array(), assets = Json::array();
    buffers.push_back({{"bufferKey",cook.buffer_key},{"descriptor",cook.descriptor}});
    sources.push_back({{"entityId",entity_id},{"componentId",source_id},{"bufferKey",cook.buffer_key},
        {"busId","master"},{"volume",0.8},{"loop",loop},{"playOnStart",true},{"spatial",false},
        {"nativeTransport",nullptr}});
    assets.push_back({{"assetId",source.asset_id},{"assetVersionId",source.version_id},
        {"sourceBlobHash",source.blob_hash},{"sourceMetadataHash",source.metadata_hash},
        {"cookProfileId","gg-audio-pcm-1"},{"blockHash",source.blob_hash},{"mediaType","audio/wav"},
        {"bytes",std::to_string(wav.size())}});
    return {
        {"bundleFormat","gg-runtime-bundle-1.2"},{"capabilitySet","scene2-media-physics-1"},
        {"unitsVersion","gg-plane-down-radian-runtime-1"},{"compilerBuild",build},
        {"catalogHash",contracts::graph_nodes_hash()},{"schemaCatalogHash",registry},{"runtimeProfileId",profile},
        {"runtimeProfileHash",profile_hash},{"fixedStepHz",60},{"unitsPerMeter",100},{"entrySceneId",scene_id},
        {"inputPolicy","gg-action-state-1"},{"requiredCapabilities",Json::array({"audio.io.v1"})},
        {"graphs",Json::array()},{"blocks",blocks},{"assets",assets},{"inputMaps",Json::object()},
        {"scene",{{"documentId",scene_id},{"planes",{{plane_id,{{"name","Ground"},{"baseHeight",0}}}}},
                  {"entities",entities},{"activeCamera",{{"entityId",entity_id},{"componentId",camera_id}}}}},
        {"render",{{"profileId","gg-webgl1-quad80-1"},{"clearColor","#000000ff"},
                   {"textures",Json::array()},{"bindings",Json::array()}}},
        {"audio",{{"profileId","gg-audio-io-1"},{"buffers",buffers},{"sources",sources},{"buses",Json::array()},
                  {"masterBusId","master"},{"listenerEntityId",nullptr}}},
        {"physics",{{"profileId","gg-box2d-3.1.1-scalar-1"},
                    {"gravityAuthorUnitsPerSecondSquared",xy(0,9.80665*100)},{"substeps",4},
                    {"maxLinearSpeedMetersPerSecond",200},{"heightPolicy","interval_intersection_closed"},
                    {"categoryPairs",pairs},{"materials",Json::array()},{"contactEnterDistanceMeters",0.005},
                    {"contactExitDistanceMeters",0.01},{"maxBodies",10000},{"maxShapes",40000},{"maxPairs",8192}}},
    };
}

std::string base64(std::string_view raw) {
    constexpr std::string_view table="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string output;output.reserve((raw.size()+2)/3*4);
    for (std::size_t i=0;i<raw.size();i+=3) {
        const unsigned first=static_cast<unsigned char>(raw[i]);
        const unsigned second=i+1<raw.size()?static_cast<unsigned char>(raw[i+1]):0;
        const unsigned third=i+2<raw.size()?static_cast<unsigned char>(raw[i+2]):0;
        output += table[first>>2];
        output += table[((first&3)<<4)|(second>>4)];
        output += i+1<raw.size()?table[((second&15)<<2)|(third>>6)]:'=';
        output += i+2<raw.size()?table[third&63]:'=';
    }
    return output;
}

// 宿主：按合同回复音频请求，并留下每一步的证据。unlocked 表示真实用户手势已经发生。
class Host {
    std::string epoch_=random_uuid();
    std::deque<Json> pending_;
    std::map<std::string,std::string> contents_;
    std::set<std::string> released_;
    RuntimePort port_;
public:
    Json steps=Json::array(), resources=Json::array();
    bool unlocked=false;
    std::uint64_t event_seq=0;
    explicit Host(const std::string& profile_hash,const std::string& build)
        :port_({epoch_,profile,profile_hash,build,"native",true,random_uuid,
                [this](const Json& request){pending_.push_back(request);}}) {}
    void register_file(const fs::path& file) {
        auto bytes=read(file,8*1024*1024);
        contents_.emplace(hash(bytes),std::move(bytes));
    }
    // 资源块与清单分开登记：宿主按摘要提供原始字节。
    void register_bytes(std::string key,std::string bytes) { contents_.emplace(std::move(key),std::move(bytes)); }
    Json call(const std::string& method,const Json& params) {
        const Json request={{"protocolVersion","1.1"},{"requestId",random_uuid()},{"method",method},{"params",params}};
        const auto reply=parse(port_.submit(request.dump()));
        record(method,{ {"request",request},{"reply",reply} });
        if (!reply.at("ok").get<bool>()) throw Error(text(reply.at("error").at("code")));
        if(method=="runtime.stop" || method=="runtime.dispose")released_.insert(text(reply.at("data").at("runtimeId")));
        return reply.at("data");
    }
    void record(const std::string& label,const Json& value) { steps.push_back({{"label",label},{"value",value}}); }
    Json snapshot(const std::string& runtime) { return port_.audio_snapshot(runtime); }
    Json audio_reply(const Json& request) {
        const auto& params=request.at("params");const auto method=text(request.at("method"));
        Json data;
        if(method=="audio.voice.start") data={{"voiceId",params.at("voiceId")},
            {"state",unlocked?"scheduled":"blocked"},{"backend","webaudio_f32"},
            {"evidence",unlocked?"web_audio_scheduled":"gesture_required"}};
        else if(method=="audio.voice.pause") data={{"voiceId",params.at("voiceId")},{"state","paused"}};
        else if(method=="audio.voice.resume") data={{"voiceId",params.at("voiceId")},{"state","scheduled"}};
        else if(method=="audio.voice.stop") data={{"voiceId",params.at("voiceId")},{"state","stopped"}};
        else throw Error("DEV_AUDIO_METHOD");
        return {{"protocolVersion","1.1"},{"epoch",epoch_},{"runtimeId",request.at("runtimeId")},
            {"requestId",request.at("requestId")},{"method",method},{"ok",true},{"data",data}};
    }
    Json observe(const std::string& runtime,const std::string& voice,const char* state,const char* evidence) {
        return {{"protocolVersion","1.1"},{"epoch",epoch_},{"runtimeId",runtime},
            {"eventSeq",std::to_string(++event_seq)},{"event","audio.voice_observed"},
            {"data",{{"voiceId",voice},{"sourceOrdinal","1"},{"state",state},{"evidence",evidence},
                     {"positionSource","unavailable"},{"positionFrame",nullptr},{"part",nullptr},{"reasonCode",""}}}};
    }
    Json unlock_event(const std::string& runtime) {
        unlocked=true;
        return {{"protocolVersion","1.1"},{"epoch",epoch_},{"runtimeId",runtime},{"eventSeq",std::to_string(++event_seq)},
            {"event","audio.unlocked"},{"data",{{"backend","webaudio_f32"},{"evidence","audio_context_running"}}}};
    }
    // 事件与回执都先经过端口；释放之后的迟到回复按代次丢弃，不视为错误。
    void deliver(const std::string& runtime,const Json& message) {
        const bool stale=released_.contains(runtime);
        const auto accepted=stale?false:port_.audio_complete(runtime,port_.audio_generation(runtime),message);
        record("deliver",{{"message",message},{"accepted",accepted},{"released",stale}});
    }
    unsigned pump(double elapsed) {
        const auto completed=port_.advance(elapsed,1);
        while (!pending_.empty()) {
            const auto request=std::move(pending_.front());pending_.pop_front();
            const auto method=text(request.at("method"));
            if(method=="resource.read") {
                const auto& p=request.at("params");
                const auto& content=contents_.at(text(p.at("hash")));
                const auto offset=runtime_u64(p.at("offset"));
                require(offset<=content.size(),"DEV_RESOURCE_OFFSET");
                const auto count=std::min<std::uint64_t>({p.at("maxBytes").get<unsigned>(),content.size()-offset,4096});
                const auto bytes=std::string_view(content).substr(offset,count);
                const Json reply={{"protocolVersion","1.0"},{"runtimeId",request.at("runtimeId")},{"epoch",request.at("epoch")},
                    {"requestId",request.at("requestId")},{"ok",true},{"data",{{"offset",p.at("offset")},{"decodedBytes",count},
                        {"base64",base64(bytes)},{"eof",offset+count==content.size()}}}};
                require(port_.accepts_completion(reply),"DEV_RESOURCE_RECEIPT_STALE");
                port_.resource_complete(reply);
                resources.push_back({{"hash",p.at("hash")},{"offset",p.at("offset")},{"bytes",count},{"rawSha256",hash(bytes)}});
                continue;
            }
            const auto runtime=text(request.at("runtimeId"));
            record("host_request",request);
            const auto reply=audio_reply(request);
            deliver(runtime,reply);
        }
        return completed;
    }
};

Json ready(Host& actor,const Json& artifact) {
    const auto create=actor.call("runtime.create",{{"bundle",artifact},{"profileId",profile},{"seed","1"}});
    const auto id=text(create.at("runtimeId"));
    for (unsigned i=0;i<64;++i) {
        actor.pump(0);
        const auto frame=actor.call("runtime.read",{{"runtimeId",id},{"afterEntityId",nullptr},{"readFrameId",nullptr},
            {"readSnapshotTick",nullptr},{"limit",100}});
        if (frame.at("state")=="READY" || frame.at("state")=="FAILED")
            return {{"runtimeId",id},{"state",frame.at("state")},{"diagnostics",frame.at("diagnostics")}};
    }
    throw Error("DEV_RUNTIME_NOT_READY");
}

void tick(Host& actor,unsigned times) {
    for (unsigned i=0;i<times;++i) require(actor.pump(1000.0/60)==1,"DEV_FIXED_STEP_NOT_COMMITTED");
}

std::string voice_state(const Json& snapshot) {
    const auto& voices=snapshot.at("voices");
    return voices.empty()?std::string("none"):text(voices.at(0).at("state"));
}

// 三个场景：locked（未解锁时首拍即丢弃）、once（解锁后播放并自然结束）、loop（暂停、恢复、停止）。
Json run(const fs::path& manifest,const Json& artifact,const Json& bundle,const std::string& name,
    const WavCook& cook,const WavCookSource& source,std::string_view wav) {
    const bool loop=name=="loop", locked=name=="locked";
    Host actor(contracts::audio_profile_hash(),text(bundle.at("compilerBuild")));
    write(manifest,bundle.dump());actor.register_file(manifest);
    // 加载器会逐块索要原始字节：WAV 原件和按 firstFrame 切出的 PCM 块。
    actor.register_bytes(source.blob_hash,std::string(wav));
    const auto bytes_per_frame=std::uint64_t{cook.pcm.channels}*4;
    for(const auto& chunk:cook.descriptor.at("once").at("chunks")) {
        const auto first=runtime_u64(chunk.at("firstFrame"))*bytes_per_frame;
        const auto count=runtime_u64(chunk.at("block").at("bytes"));
        require(first+count<=cook.pcm.pcm.size(),"DEV_PCM_CHUNK_RANGE");
        actor.register_bytes(text(chunk.at("block").at("hash")),
            std::string(std::string_view(cook.pcm.pcm).substr(static_cast<std::size_t>(first),static_cast<std::size_t>(count))));
    }
    actor.unlocked=!locked;
    const auto started=ready(actor,artifact);
    check(started.at("state")=="READY","DEV_RUNTIME_NOT_READY "+started.dump());
    const auto id=text(started.at("runtimeId"));
    actor.call("runtime.start",{{"runtimeId",id}});
    actor.pump(0);
    tick(actor,1);
    const auto first=actor.snapshot(id);
    check(voice_state(first)==(locked?"blocked":"scheduled"),"DEV_VOICE_AFTER_FIRST_TICK "+first.dump());
    if(locked) {
        // 用户手势到达：解锁只改变之后的受理，已丢弃的 blocked 音源不补响。
        actor.deliver(id,actor.unlock_event(id));
        const auto after=actor.snapshot(id);
        check(after.at("unlocked")==true && voice_state(after)=="blocked","DEV_UNLOCK "+after.dump());
    } else if(!loop) {
        // WebAudio 的排程与自然结束都只以真实事件作证据。
        const auto voice=text(first.at("voices").at(0).at("voiceId"));
        actor.deliver(id,actor.observe(id,voice,"scheduled","web_audio_scheduled"));
        actor.record("observed_scheduled",actor.snapshot(id));
        actor.deliver(id,actor.observe(id,voice,"ended","web_audio_onended"));
        const auto ended=actor.snapshot(id);
        check(ended.at("voices").empty(),"DEV_VOICE_NOT_ENDED "+ended.dump());
    } else {
        actor.call("runtime.pause",{{"runtimeId",id}});actor.pump(0);
        const auto paused=actor.snapshot(id);
        check(voice_state(paused)=="paused","DEV_PAUSE_STATE "+paused.dump());
        actor.call("runtime.resume",{{"runtimeId",id}});actor.pump(0);
        const auto resumed=actor.snapshot(id);
        check(voice_state(resumed)=="scheduled","DEV_RESUME_STATE "+resumed.dump());
        actor.record("before_stop",resumed);
    }
    actor.call("runtime.stop",{{"runtimeId",id}});
    actor.pump(0);
    actor.call("runtime.dispose",{{"runtimeId",id}});
    return {{"runtimeId",id},{"steps",actor.steps},{"resources",actor.resources}};
}
}

int main(int argc,char** argv) {
    try {
        require(argc==4,"usage: gg-audio-dev <input.wav> <metadata.json> <new-output-directory>");
        const auto wav=read(fs::u8path(argv[1]),64ULL*1024*1024);
        const auto metadata=read(fs::u8path(argv[2]),1024*1024);
        const auto self=read(fs::absolute(fs::u8path(argv[0])),256ULL*1024*1024);
        // 实际执行的 cooker 就是本驱动：摘要取自身可执行文件的原始字节。
        const auto cooker_build=hash(self);
        check_cooker_build(cooker_build,self);
        const auto profile_hash=contracts::audio_profile_hash();
        require(!profile_hash.empty(),"DEV_AUDIO_PROFILE_MISSING");
        const WavCookSource source{asset_id,version_id,hash(wav),hash(metadata),metadata};
        const auto cook=cook_whole_wav(cooker_build,profile_hash,source,wav);
        const auto output=fs::u8path(argv[3]);
        if (fs::exists(output)) {
            require(fs::is_directory(output) && fs::is_empty(output),"DEV_OUTPUT_NOT_EMPTY");
        } else require(fs::create_directory(output),"DEV_OUTPUT_CREATE");
        Json receipt={{"profileHash",profile_hash},{"cookerBuild",cooker_build},
            {"source",{{"assetId",asset_id},{"versionId",version_id},{"blobHash",source.blob_hash},
                       {"metadataHash",source.metadata_hash},{"bytes",std::to_string(wav.size())}}},
            {"cook",{{"cookKey",cook.cook_key},{"bufferKey",cook.buffer_key},{"pcmHash",hash(cook.pcm.pcm)},
                     {"pcmBytes",std::to_string(cook.pcm.pcm.size())},{"frames",std::to_string(cook.pcm.frames)},
                     {"descriptor",cook.descriptor}}},{"scenarios",Json::object()}};
        for (const auto& name : {"locked","once","loop"}) {
            const bool loop=std::string_view(name)=="loop";
            const auto bundle=build_bundle(cook,source,wav,loop,cooker_build,profile_hash);
            require(contracts::check_bundle_profile(bundle,profile,profile_hash)==contracts::BundleProfile::audio_dev,
                    "DEV_AUDIO_PROFILE");
            const auto bytes=bundle.dump();const auto digest=hash(bytes);
            // Artifact 大小是清单加全部块，加载器按此核对总长度。
            std::uint64_t total=bytes.size();
            for(const auto& block:bundle.at("blocks"))total+=runtime_u64(block.at("bytes"));
            const Json artifact={{"artifactId",random_uuid()},{"kind","runtime_bundle"},{"contentHash",digest},
                {"manifestHash",digest},{"bytes",std::to_string(total)}};
            write(output/("artifact-"+std::string(name)+".json"),artifact.dump(2));
            receipt["scenarios"][name]=run(output/("manifest-"+std::string(name)+".json"),artifact,bundle,name,cook,source,wav);
        }
        const auto path=output/"audio-receipt.json";
        write(path,receipt.dump(2));
        std::cout << path.string() << '\n';
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
