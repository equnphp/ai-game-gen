// 回执、只读帧和事件分别保留；读取不会推进模拟，所有修改只在actor调用栈发生。
#include "engine/port.hpp"
#include "engine/sprite_host.hpp"
#include "engine/audio_voices.hpp"
#include "engine/catalog.hpp"
#include <algorithm>
#include <chrono>
#include <cmath>
#include <deque>
#include <list>
#include <set>
#include <vector>
namespace gg::runtime {
namespace {
using Clock=std::chrono::steady_clock;
const Json& protocol(const std::string& version){return contracts::runtime_port(version);}
void check_method(const Json& value,const std::string& version,const std::string& direction,const std::string& method) {
    require(protocol(version).at("$defs").at(direction).contains(method),"METHOD_NOT_SUPPORTED");
    schema_check_definition(value,protocol(version),"/$defs/"+direction+"/"+method);
}
Json diagnostic(const std::string& code) {
    return {{"code",code},{"severity","error"},{"documentId",nullptr},{"path",nullptr},{"sourceIds",Json::array()},
        {"messageKey","runtime."+code},{"args",Json::object()}};
}
}
class RuntimePort::Impl {
public:
    struct Operation {std::string id,request;unsigned requested=0,completed=0;};
    struct Frame {std::string id,version;std::uint64_t tick=0;Json entities=Json::array();Clock::time_point expires;};
    struct AudioRequest { std::string method, buffer_key; };
    struct Instance {
        std::string id,state="CREATED",pause_reason="none";
        Json artifact,diagnostics=Json::array();
        std::unique_ptr<BundleLoader> loader;
        std::unique_ptr<WorldRunner> world;
        std::unique_ptr<SpriteHost> graphics;
        // 整段 WAV 首变体的逻辑音源；回执与事件只对同一 generation 生效。
        std::unique_ptr<AudioVoices> audio;
        // WebAudio PCM 开发档的会话状态：在途会话请求、待装载缓冲元组、已装载缓冲与事件序号。
        std::map<std::string,AudioRequest> audio_requests;
        std::vector<std::string> audio_plan;
        std::set<std::string> audio_buffers;
        std::uint64_t audio_event_seq=0;
        bool audio_described=false;
        std::uint64_t generation=0;
        std::deque<Json> events;
        std::optional<Operation> operation;
        std::optional<Frame> frame;
        std::uint64_t seq=0,receive_seq=0,tick=0;
        double debt=0;
        bool reset_clock=true;
        unsigned hz=60;
    };
    struct Cached {std::string digest,method,result;Json completion=nullptr,lookup_summary=nullptr;std::list<std::string>::iterator order;};
    PortConfig config;
    std::map<std::string,Instance> instances;
    std::map<std::string,Cached> receipts;
    std::list<std::string> lru;
    std::size_t receipt_bytes=0;
    explicit Impl(PortConfig next):config(std::move(next)) {
        require(uuid(config.epoch) && content_hash(config.profile_hash) && config.new_id && config.host_request,"INVALID_PORT_CONFIG");
        // ST01 是原生开发版的显式路由，WASM 实例不能沿用同一配置名发布能力。
        if(contracts::native_st01_profile(config.profile_id))
            require(config.adapter=="native" && config.development,"INVALID_PORT_CONFIG");
        if(sprite_profile())require(config.adapter=="wasm" && config.development,"INVALID_PORT_CONFIG");
        if(physics_profile())require(config.adapter=="native" && config.development &&
            config.profile_hash==contracts::physics_profile_hash(),"INVALID_PORT_CONFIG");
        if(audio_profile())require(config.adapter=="native" && config.development &&
            config.profile_hash==contracts::audio_profile_hash(),"INVALID_PORT_CONFIG");
        if(webaudio_profile())require(config.adapter=="wasm" && config.development,"INVALID_PORT_CONFIG");
    }
    // PNG 开发档与 APK 主触点开发档共用 SpriteHost；后者另经私有触控桥接收已绘制帧。
    bool sprite_profile()const{return config.profile_id=="gg-wasm32-graph1-sprite-png-dev-1" ||
        config.profile_id=="gg-wasm32-apk-main-touch-dev-1";}
    bool apk_touch_profile()const{return config.profile_id=="gg-wasm32-apk-main-touch-dev-1";}
    bool physics_profile()const{return config.profile_id=="gg-native-physics-box2d-dev-1";}
    bool audio_profile()const{return config.profile_id=="gg-native-audio-pcm-dev-1";}
    bool webaudio_profile()const{return config.profile_id=="gg-wasm32-graph1-webaudio-pcm-dev-1";}
    // Host IO 1.1 音频方法集里的音源回执；与 abi.cpp 的 dispatcher 共用同一方法集语义。
    static bool audio_voice_method(const std::string& method) {
        return method=="audio.voice.start" || method=="audio.voice.pause" ||
            method=="audio.voice.resume" || method=="audio.voice.stop";
    }
    // 会话级请求（describe/buffer.load/buffer.release/host.runtime.release）只登记并送出。
    void audio_session_call(Instance& instance,const std::string& method,Json params) {
        const auto id=config.new_id();
        const auto key=params.contains("bufferKey")?text(params.at("bufferKey")):std::string{};
        require(uuid(id) && instance.audio_requests.emplace(id,AudioRequest{method,key}).second,"RNG_UNAVAILABLE");
        // audio_send 形参是 vector<Json>：裸花括号列表会按「每个键值对=一个元素」构造出六个数组，
        // 必须先合成单个请求对象再入列，宿主替身与 abi dispatcher 只认对象信封。
        audio_send({Json{{"protocolVersion","1.1"},{"epoch",config.epoch},{"runtimeId",instance.id},
            {"requestId",id},{"method",method},{"params",std::move(params)}}});
    }
    static std::string audio_entity(const Json& reference) {
        if(reference.is_string())return reference.get<std::string>();
        return text(reference.contains("entityId")?reference.at("entityId"):reference.at("id"));
    }
    void audio_issue(Instance& instance,const std::vector<AudioVoiceDiagnostic>& issues) {
        for(const auto& [source,code]:issues) {
            auto value=diagnostic(code);value["sourceIds"]=Json{source.first,source.second};
            if(instance.diagnostics.size()==256)instance.diagnostics.erase(instance.diagnostics.begin());
            instance.diagnostics.push_back(value);event(instance,"diagnostic",value);
        }
    }
    void audio_send(const std::vector<Json>& requests) { for(const auto& request:requests)config.host_request(request); }
    // 只在固定步成功提交后调用：playOnStart 的首拍与 AUDIO_PLAY 的当拍意图在这里同步产出请求。
    void audio_commit(Instance& instance,const TickReceipt& receipt) {
        if(!instance.audio)return;
        std::vector<AudioSourceKey> plays;
        for(const auto& command:receipt.outputs)
            if(command.kind==CommandKind::audio_play)plays.push_back({audio_entity(command.entity),command.component_id});
        auto batch=instance.audio->commit(instance.tick,plays);
        audio_issue(instance,batch.diagnostics);audio_send(batch.requests);
    }
    // 加载器已逐块核过原始资产与 PCM 的长度和摘要；绑定只重读 canonical PCM 并检查有限值。
    void audio_bind(Instance& instance) {
        auto blocks=instance.loader->take_audio_blocks();const auto& verified=instance.loader->verified();
        const AudioArtifactRead read=[blocks](const std::string& key,std::uint64_t offset,std::size_t maximum) {
            const auto found=blocks.find(key);require(found!=blocks.end(),"AUDIO_RESOURCE_MISSING");
            require(offset<=found->second.size(),"AUDIO_RESOURCE_LENGTH_MISMATCH");
            const auto count=static_cast<std::size_t>(std::min<std::uint64_t>(maximum,found->second.size()-offset));
            return found->second.substr(static_cast<std::size_t>(offset),count);
        };
        auto pcm=bind_audio_pcm(instance.loader->bundle(),read,64ULL*1024*1024,&verified);
        ++instance.generation;
        instance.audio=std::make_unique<AudioVoices>(instance.loader->bundle(),std::move(pcm),config.epoch,
            instance.id,instance.generation,config.new_id);
        if(webaudio_profile()) {
            // 按 Host IO 发送 artifactId 与 bufferKey，宿主从已验清单读取描述符和 PCM。
            for(const auto& row:instance.loader->bundle().at("audio").at("buffers"))
                instance.audio_plan.push_back(text(row.at("bufferKey")));
            audio_session_call(instance,"host.describe",Json::object());
        }
    }
    // WebAudio 会话与音源回执的统一 dispatcher：先会话请求，再音源待决，事件按序号登记。
    void audio_dispatch(Instance& instance,const Json& packet) {
        if(packet.contains("event")) {
            const auto seq=runtime_u64(packet.at("eventSeq"));
            // 事件序号随消费推进；迟到观察的取舍由 AudioVoices 按代内规则处理。
            if(seq>instance.audio_event_seq)instance.audio_event_seq=seq;
            if(instance.audio)(void)instance.audio->complete(instance.generation,packet);
            return;
        }
        const auto id=text(packet.at("requestId")),method=text(packet.at("method"));
        const auto session=instance.audio_requests.find(id);
        if(session!=instance.audio_requests.end()) {
            require(session->second.method==method,"HOST_REPLY_STALE");
            const auto bound=std::move(session->second.buffer_key);
            instance.audio_requests.erase(session);
            if(!packet.at("ok").get<bool>())throw Error(text(packet.at("error").at("code")));
            if(method=="host.describe") {
                const auto& audio=packet.at("data").at("audio");
                require(audio.at("backends")==Json::array({"webaudio_f32"}) &&
                    audio.at("timingClass")=="sample_scheduled","AUDIO_BACKEND_UNAVAILABLE");
                instance.audio_described=true;
                for(const auto& key:instance.audio_plan)
                    audio_session_call(instance,"audio.buffer.load",{{"artifactId",instance.artifact.at("artifactId")},{"bufferKey",key}});
            } else if(method=="audio.buffer.load") {
                const auto& data=packet.at("data");
                require(data.at("bufferKey")==bound && data.at("backend")=="webaudio_f32" &&
                    data.at("timingClass")=="sample_scheduled","AUDIO_BUFFER_RECEIPT_MISMATCH");
                require(instance.audio_buffers.insert(bound).second,"HOST_REPLY_STALE");
            } else if(method=="audio.buffer.release") {
                instance.audio_buffers.erase(text(packet.at("data").at("bufferKey")));
            }
            // READY 表示逻辑资源与宿主 AudioBuffer 均就绪；手势授权由宿主另行报告。
            if(instance.state=="LOADING" && instance.audio_described && instance.audio_buffers.size()==instance.audio_plan.size())
                state(instance,"READY","RESOURCE_READY");
            return;
        }
        if(instance.audio)(void)instance.audio->complete(instance.generation,packet);
    }
    // 排队前的活动匹配：回执按在途会话请求或音源方法集，事件按已登记事件序号。
    bool audio_accepts(const Instance& instance,const Json& packet) {
        if(packet.value("epoch","")!=config.epoch || packet.value("runtimeId","")!=instance.id)return false;
        if(packet.contains("event")) {
            const auto& kind=packet.at("event");
            if(!kind.is_string())return false;
            const auto name=text(kind);
            if(name!="audio.unlocked" && name!="audio.voice_observed")return false;
            const auto& seq=packet.at("eventSeq");
            return seq.is_string() && runtime_u64(seq)>instance.audio_event_seq;
        }
        const auto& id=packet.at("requestId"),method=packet.at("method");
        if(!id.is_string() || !method.is_string())return false;
        const auto session=instance.audio_requests.find(text(id));
        if(session!=instance.audio_requests.end())return session->second.method==text(method);
        // 音源回执乐观受理：真正的待决核验由 AudioVoices 的 pending 表逐字完成。
        return audio_voice_method(text(method));
    }
    // 释放与停止共用的音频清理：音源零淡出停止；WebAudio 档另发缓冲释放与 host.runtime.release。
    void audio_teardown(Instance& instance) {
        if(!instance.audio)return;
        audio_send(instance.audio->release());
        if(webaudio_profile()) {
            for(const auto& key:instance.audio_buffers)
                audio_session_call(instance,"audio.buffer.release",{{"bufferKey",key}});
            audio_session_call(instance,"host.runtime.release",Json::object());
            instance.audio_requests.clear();instance.audio_buffers.clear();
        }
        instance.audio.reset();
    }
    WorldRunner& touch_runner(const std::string& runtime) {
        auto it=instances.find(runtime);
        require(it!=instances.end() && it->second.world &&
            (it->second.state=="READY" || it->second.state=="RUNNING" || it->second.state=="PAUSED"),"RUNTIME_STATE_INVALID");
        return *it->second.world;
    }
    WorldRunner& touch_world(const std::string& runtime,const std::string& world) {
        auto& runner=touch_runner(runtime);
        require(runner.published_scene().id()==world,"TOUCH_WORLD_MISMATCH");
        return runner;
    }
    void event(Instance& instance,const std::string& kind,const Json& data) {
        require(instance.seq<UINT64_MAX,"EVENT_SEQUENCE_EXHAUSTED");
        Json item={{"seq",std::to_string(instance.seq+1)},{"runtimeId",instance.id},{"bundleHash",instance.artifact.at("manifestHash")},
            {"tick",std::to_string(instance.tick)},{"kind",kind},{"data",data}};
        schema_check_definition(item,protocol("1.1"),"/$defs/event");
        instance.events.push_back(std::move(item));++instance.seq;if(instance.events.size()>256)instance.events.pop_front();
    }
    void state(Instance& instance,const std::string& target,const std::string& reason) {
        if(instance.state==target)return;event(instance,"state_changed",{{"from",instance.state},{"to",target},{"reasonCode",reason}});instance.state=target;
    }
    void fail(Instance& instance,const std::string& code) {
        audio_teardown(instance);
        if(instance.graphics)instance.graphics->release();
        if(instance.loader)instance.loader->cancel();
        if(instance.diagnostics.size()==256)instance.diagnostics.erase(instance.diagnostics.begin());
        auto value=diagnostic(code);instance.diagnostics.push_back(value);event(instance,"diagnostic",value);finish_operation(instance,"failed");state(instance,"FAILED",code);
    }
    void finish_operation(Instance& instance,const std::string& reason) {
        if(!instance.operation)return;const auto& operation=*instance.operation;
        Json completion={{"kind","step"},{"operationId",operation.id},{"completedTicks",operation.completed},{"reason",reason}};
        if(receipts.contains(operation.request))receipts.at(operation.request).completion=completion;
        event(instance,"step_completed",{{"operationId",operation.id},{"requestedTicks",operation.requested},
            {"completedTicks",operation.completed},{"reason",reason},{"location",nullptr}});
        instance.operation.reset();instance.pause_reason="step_complete";
    }
    void stop(Instance& instance) {
        if(instance.state=="STOPPED")return;finish_operation(instance,"stopped");
        // 先使本代失效并释放全部音源，再通知宿主清理；迟到回执按代次丢弃。
        audio_teardown(instance);
        if(instance.graphics)instance.graphics->release();
        if(instance.loader){instance.loader->cancel();instance.loader.reset();}
        InputResetReceipt reset;
        if(instance.world){instance.world->discard_candidate_tick();reset=instance.world->reset_input();instance.world->stop();instance.world.reset();}
        event(instance,"input_reset",{{"reason","stop"},{"clearedSources",reset.sources},{"cancelledFutureInputs",reset.future_updates}});
        instance.frame.reset();instance.debt=0;instance.pause_reason="none";state(instance,"STOPPED","STOP_REQUESTED");
    }
    Json pending(const Instance& instance)const {
        if(!instance.operation)return nullptr;const auto& operation=*instance.operation;
        return {{"operationId",operation.id},{"kind","step"},{"requestedTicks",operation.requested},{"completedTicks",operation.completed}};
    }
    Json read(Instance& instance,const Json& params,const std::string& version) {
        const auto now=Clock::now();const bool first=params.at("afterEntityId").is_null() && params.at("readSnapshotTick").is_null();
        if(first) {
            if(version=="1.1")require(params.at("readFrameId").is_null(),"CURSOR_EXPIRED");
            if(version=="1.1" || !instance.frame || instance.frame->version!=version || instance.frame->tick!=instance.tick || instance.frame->expires<=now) {
                Frame frame;frame.id=config.new_id();frame.version=version;frame.tick=instance.tick;frame.expires=now+std::chrono::seconds(2);
                if(instance.world && instance.state!="STOPPED") {
                    const auto& scene=instance.world->published_scene();
                    for(const auto& [id,entity]:scene.entities()) {
                        auto value=scene.author_projection(id);
                        // 只从已发布帧取运行态脚底高度，暂停中的候选修改对普通读不可见。
                        if(version=="1.1"){value["worldPosition"]={{"x",entity.world.tx},{"y",entity.world.ty}};value["height"]=entity.height();}
                        frame.entities.push_back(std::move(value));
                    }
                }
                instance.frame=std::move(frame);
            }
        } else {
            require(!params.at("afterEntityId").is_null() && !params.at("readSnapshotTick").is_null(),"CURSOR_EXPIRED");
            require(instance.frame && instance.frame->version==version && instance.frame->expires>now && runtime_u64(params.at("readSnapshotTick"))==instance.frame->tick,"CURSOR_EXPIRED");
            if(version=="1.1")require(params.at("readFrameId")==instance.frame->id,"CURSOR_EXPIRED");
        }
        const auto& frame=*instance.frame;const auto after=first?"":text(params.at("afterEntityId"));Json values=Json::array();bool more=false,found=after.empty();
        for(const auto& entity:frame.entities) {
            const auto id=text(entity.at("id"));if(id==after)found=true;if(id<=after)continue;
            if(values.size()==params.at("limit").get<std::size_t>()){more=true;break;}values.push_back(entity);
        }
        require(found,"CURSOR_EXPIRED");
        Json result={{"runtimeId",instance.id},{"state",instance.state},{"tick",std::to_string(instance.tick)},{"bundleHash",instance.artifact.at("manifestHash")},
            {"profileId",config.profile_id},{"readSnapshotTick",std::to_string(frame.tick)},{"entities",values},
            {"nextAfter",more?values.back().at("id"):Json(nullptr)},{"diagnostics",instance.diagnostics}};
        if(version=="1.1") {result["epoch"]=config.epoch;result["readFrameId"]=frame.id;result["nextTick"]=std::to_string(instance.tick);
            result["pauseReason"]=instance.pause_reason;result["pendingOperation"]=pending(instance);}
        return result;
    }
    Json invoke(const Json& request) {
        const auto version=text(request.at("protocolVersion")),method=text(request.at("method"));const auto& params=request.at("params");
        if(method=="runtime.describe") {
            const bool st01=contracts::native_st01_profile(config.profile_id);
            const Json profile={{"id",config.profile_id},{"hash",config.profile_hash},
                {"irRevisions",st01?Json{"1.2","1.3"}:Json{"1.2"}},
                {"capabilities",st01?Json{"graph1.base.v1","graph2.events.v1","scene.transform.v1"}:
                    // APK 触控档只多报实际已接通的私有主触点能力。
                    apk_touch_profile()?Json{"graph1.base.v1","host.io.1.1","render.webgl1.quad80.v1","gameplay.touch.primary.v1"}:
                    sprite_profile()?Json{"graph1.base.v1","host.io.1.1","render.webgl1.quad80.v1"}:
                    physics_profile()?Json{"graph1.base.v1","physics.box2d.core.v1"}:
                    audio_profile()?Json{"graph1.base.v1","audio.io.v1"}:
                    webaudio_profile()?Json{"graph1.base.v1","audio.io.v1","host.io.1.1"}:Json{"scene2-graph1-first-path-1"}}};
            Json methods={"runtime.describe","runtime.create","runtime.start","runtime.pause","runtime.resume","runtime.stop","runtime.dispose",
                "runtime.input","runtime.read","runtime.events.read","runtime.request.lookup"};if(config.development)methods.push_back("runtime.step");
            return {{"apiVersion",version},{"epoch",config.epoch},{"adapterKind",config.adapter},{"runtimeBuild",config.build},
                {"profiles",Json::array({profile})},
                {"methods",methods},{"debugCapabilities",Json::array()},
                {"limits",{{"inputBytes",2097152},{"outputBytes",8388608},{"eventRing",256},{"eventPage",100},{"entityPage",100},{"requestReceipts",1024},{"maxRuntimes",1}}}};
        }
        if(method=="runtime.request.lookup") {
            const auto id=text(params.at("lookupRequestId"));const bool found=receipts.contains(id) && !receipts.at(id).result.empty();
            require(id!=text(request.at("requestId")),"LOOKUP_SELF_REFERENCE");Json receipt=nullptr;
            if(found) {
                const auto& cached=receipts.at(id);
                if(version=="1.0") {require(cached.method!="runtime.request.lookup","LOOKUP_RECEIPT_UNSUPPORTED");receipt=parse(cached.result,8388608);}
                else if(cached.method=="runtime.request.lookup")receipt={{"kind","lookup"},{"summary",cached.lookup_summary}};
                else receipt={{"kind","operation"},{"requestId",id},{"method",cached.method},{"reply",parse(cached.result,8388608)}};
            }
            Json data={{"lookupRequestId",id},{"status",found?"found":"not_found"},{"receipt",receipt}};
            if(version=="1.1")data["completion"]=found?receipts.at(id).completion:Json(nullptr);return data;
        }
        if(method=="runtime.create") {
            require(instances.empty(),"RUNTIME_LIMIT_EXCEEDED");require(params.at("profileId")==config.profile_id,"RUNTIME_PROFILE_UNSUPPORTED");
            (void)runtime_u64(params.at("seed"));const auto& artifact=params.at("bundle");const auto id=config.new_id();require(uuid(id) && !instances.contains(id),"RNG_UNAVAILABLE");
            Instance instance;instance.id=id;instance.artifact=artifact;
            instance.loader=std::make_unique<BundleLoader>(artifact,config.epoch,id,config.profile_id,config.profile_hash,config.new_id,config.host_request);
            event(instance,"state_changed",{{"from",nullptr},{"to","CREATED"},{"reasonCode","CREATE_ACCEPTED"}});instances.emplace(id,std::move(instance));
            return {{"runtimeId",id},{"state","CREATED"},{"bundleHash",artifact.at("manifestHash")},{"profileId",config.profile_id}};
        }
        const auto id=text(params.at("runtimeId"));require(instances.contains(id),"NOT_FOUND");auto& instance=instances.at(id);
        if(method=="runtime.dispose"){stop(instance);instances.erase(id);return {{"runtimeId",id},{"disposed",true}};}
        if(method=="runtime.stop"){stop(instance);return {{"runtimeId",id},{"state","STOPPED"},{"tick",std::to_string(instance.tick)}};}
        if(method=="runtime.read")return read(instance,params,version);
        if(method=="runtime.events.read") {
            const auto after=runtime_u64(params.at("afterSeq"));Json events=Json::array();std::uint64_t next=after;
            for(const auto& event:instance.events)if(runtime_u64(event.at("seq"))>after && events.size()<params.at("limit").get<std::size_t>()){
                auto value=event;if(version=="1.0" && value.at("kind")=="input_reset"){value["kind"]="diagnostic";value["data"]=diagnostic("INPUT_RESET");}
                events.push_back(std::move(value));next=runtime_u64(event.at("seq"));
            }
            const auto oldest=instance.events.empty()?0:runtime_u64(instance.events.front().at("seq"));
            return {{"runtimeId",id},{"events",events},{"nextSeq",std::to_string(next)},{"gap",after!=0 && oldest>0 && after<oldest-1},
                {"oldestSeq",std::to_string(oldest)},{"latestSeq",std::to_string(instance.seq)}};
        }
        if(method=="runtime.start" || method=="runtime.pause" || method=="runtime.resume") {
            const auto expected=method=="runtime.start"?"READY":method=="runtime.pause"?"RUNNING":"PAUSED";
            require(instance.state==expected && !instance.operation,"RUNTIME_STATE_INVALID");
            if(method!="runtime.pause" && instance.graphics)require(instance.graphics->ready(),"RENDER_TARGET_NOT_READY");
            if(method=="runtime.start")instance.world->start();else if(method=="runtime.pause")instance.world->pause();else instance.world->resume();
            if(instance.audio && method=="runtime.pause")audio_send(instance.audio->pause());
            if(instance.audio && method=="runtime.resume")audio_send(instance.audio->resume());
            const auto target=method=="runtime.pause"?"PAUSED":"RUNNING";instance.pause_reason=method=="runtime.pause"?"user":"none";
            instance.reset_clock=true;instance.debt=0;
            state(instance,target,"USER_REQUESTED");return {{"runtimeId",id},{"state",target},{"tick",std::to_string(instance.tick)}};
        }
        if(method=="runtime.input") {
            require(instance.state=="RUNNING","RUNTIME_STATE_INVALID");require(instance.receive_seq<UINT64_MAX,"INPUT_SEQUENCE_EXHAUSTED");
            instance.receive_seq=instance.world->inject(runtime_u64(params.at("atTick")),params.at("player").get<unsigned>(),params.at("actions"));Json actions=Json::array();
            for(auto action=params.at("actions").begin();action!=params.at("actions").end();++action)actions.push_back(action.key());
            return {{"runtimeId",id},{"atTick",params.at("atTick")},{"acceptedActions",actions},{"receiveSeq",std::to_string(instance.receive_seq)}};
        }
        if(method=="runtime.step") {
            require(config.development,"DEV_ONLY");require(instance.state=="PAUSED" && !instance.operation,"RUNTIME_STATE_INVALID");
            if(instance.graphics)require(instance.graphics->ready(),"RENDER_TARGET_NOT_READY");
            Operation operation{config.new_id(),text(request.at("requestId")),params.at("ticks").get<unsigned>(),0};
            auto data=Json{{"runtimeId",id},{"operationId",operation.id},{"requestedTicks",operation.requested},{"acceptedAtTick",std::to_string(instance.tick)}};
            instance.operation=std::move(operation);return data;
        }
        if(method=="runtime.writeback.plan")throw Error(config.development?"WRITEBACK_UNAVAILABLE":"DEV_ONLY");
        throw Error(config.development?"CAPABILITY_NOT_IMPLEMENTED":"DEV_ONLY");
    }
    void trim(std::size_t bytes) {
        require(bytes<=8388608,"LIMIT_EXCEEDED");
        while(!lru.empty() && (receipts.size()>=1024 || receipt_bytes+bytes>16777216)) {
            auto found=receipts.find(lru.front());receipt_bytes-=found->second.result.size();receipts.erase(found);lru.pop_front();
        }
    }
};
RuntimePort::RuntimePort(PortConfig config):impl_(std::make_unique<Impl>(std::move(config))){}
RuntimePort::~RuntimePort()=default;
const WorldRunner& RuntimePort::published_world(const std::string& runtime)const{
    const auto it=impl_->instances.find(runtime);
    require(impl_->physics_profile() && it!=impl_->instances.end() && it->second.world,"RUNTIME_STATE_INVALID");
    return *it->second.world;
}
std::string RuntimePort::submit(std::string_view raw) {
    auto request=parse(raw);require(request.is_object() && request.contains("requestId") && uuid(text(request.at("requestId"))),"INVALID_MESSAGE");
    const auto id=text(request.at("requestId")),version=text(request.at("protocolVersion")),method=text(request.at("method"));
    auto rejected=[&](const std::string& code){return Json{{"protocolVersion",version},{"requestId",id},{"ok",false},
        {"error",{{"code",code},{"messageKey","runtime."+code},{"outcome","not_submitted"},{"retryable",false}}}}.dump();};
    try{check_method(request,version,"requests",method);}catch(const Error& error){return rejected(error.code);}
    const auto digest=hash(request.dump());
    if(impl_->receipts.contains(id)) {
        auto& cached=impl_->receipts.at(id);if(cached.digest!=digest)return rejected("REQUEST_ID_CONFLICT");impl_->lru.splice(impl_->lru.end(),impl_->lru,cached.order);return cached.result;
    }
    Json reply;
    try{reply={{"protocolVersion",version},{"requestId",id},{"ok",true},{"data",impl_->invoke(request)}};}
    catch(const Error& error){reply={{"protocolVersion",version},{"requestId",id},{"ok",false},{"error",{{"code",error.code},{"messageKey","runtime."+error.code},{"outcome","known_failure"},{"retryable",false}}}};}
    try{check_method(reply,version,"replies",method);}catch(...){throw std::logic_error("RUNTIME_REPLY_SCHEMA_INVALID");}
    auto result=reply.dump();impl_->trim(result.size());impl_->lru.push_back(id);
    Json summary=nullptr;
    if(method=="runtime.request.lookup") {
        const bool success=reply.at("ok").get<bool>();const auto target=text(request.at("params").at("lookupRequestId"));
        Json receipt_target=nullptr,completion_id=nullptr;
        if(success && reply.at("data").at("status")=="found") {
            receipt_target=target;
            if(reply.at("data").contains("completion") && !reply.at("data").at("completion").is_null())completion_id=reply.at("data").at("completion").at("operationId");
        }
        summary={{"requestId",id},{"protocolVersion",version},{"method",method},{"requestHash",digest},{"replyHash",hash(result)},{"targetRequestId",target},
            {"outcome",success?"ok":"error"},{"status",success?reply.at("data").at("status"):Json(nullptr)},
            {"errorCode",success?Json(nullptr):reply.at("error").at("code")},{"receiptTargetRequestId",receipt_target},{"completionOperationId",completion_id}};
    }
    try{impl_->receipts.emplace(id,Impl::Cached{digest,method,result,nullptr,summary,std::prev(impl_->lru.end())});}
    catch(...){impl_->lru.pop_back();throw;}impl_->receipt_bytes+=result.size();return result;
}
void RuntimePort::resource_complete(const Json& result) {
    const auto id=text(result.at("runtimeId"));require(impl_->instances.contains(id),"RESOURCE_EPOCH_MISMATCH");auto& instance=impl_->instances.at(id);
    if(result.value("protocolVersion","")=="1.1" && instance.graphics) {
        if(!instance.graphics->accepts(result))throw Error("HOST_REPLY_STALE");
        try {
            instance.graphics->complete(result);
            if(result.value("event","")=="render.context_lost" && instance.world) {
                auto& world=*instance.world;
                world.discard_candidate_tick();world.reset_input();instance.reset_clock=true;instance.debt=0;
                impl_->finish_operation(instance,"cancelled");
                if(instance.state=="RUNNING"){world.pause();instance.pause_reason="host_background";
                    impl_->state(instance,"PAUSED","RENDER_CONTEXT_LOST");}
                impl_->event(instance,"diagnostic",diagnostic("RENDER_CONTEXT_LOST"));
            }
        } catch(const Error& error){impl_->fail(instance,error.code);}
        return;
    }
    // WebAudio PCM 开发档：1.1 音频回执/事件进实际 dispatcher；native 音频档仍走 audio_complete。
    if(result.value("protocolVersion","")=="1.1" && instance.audio) {
        require(impl_->webaudio_profile(),"HOST_REPLY_STALE");
        try {impl_->audio_dispatch(instance,result);}
        catch(const Error& error){impl_->fail(instance,error.code);}
        return;
    }
    require(instance.state=="LOADING" && instance.loader,"RESOURCE_LOADER_INACTIVE");
    try{instance.loader->complete(result);}catch(const Error& error){if(instance.loader->failed())impl_->fail(instance,error.code);else throw;}
}
bool RuntimePort::accepts_completion(const Json& result)const {
    if(!result.is_object() || !result.contains("runtimeId") || !result.at("runtimeId").is_string())return false;
    const auto id=text(result.at("runtimeId"));const auto found=impl_->instances.find(id);
    if(found!=impl_->instances.end() && result.value("protocolVersion","")=="1.1") {
        if(found->second.graphics)return found->second.graphics->accepts(result);
        if(found->second.audio && impl_->webaudio_profile())return impl_->audio_accepts(found->second,result);
        return false;
    }
    return found!=impl_->instances.end() && found->second.state=="LOADING" && found->second.loader && found->second.loader->accepts(result);
}
void RuntimePort::present_touch_frame(const std::string& runtime,TouchFrame frame) {
    auto& runner=impl_->touch_world(runtime,frame.world);
    runner.present_touch_frame(std::move(frame));
}
void RuntimePort::touch_pointer(const std::string& runtime,const std::string& world,const TouchPointer& point) {
    impl_->touch_world(runtime,world).touch_pointer(point);
}
void RuntimePort::cancel_touch(const std::string& runtime,const std::string& world,std::uint64_t generation) {
    impl_->touch_world(runtime,world).cancel_touch(generation);
}
void RuntimePort::present_touch_surface(const std::string& runtime,std::uint64_t frame_id,std::uint64_t surface_generation,
    const engine::Affine2D& surface_to_local) {
    const auto found=impl_->instances.find(runtime);
    require(found!=impl_->instances.end() && found->second.world,"RUNTIME_STATE_INVALID");
    auto& instance=found->second;auto& runner=*instance.world;
    // 只有宿主回执 submitted 的帧才拥有可命中的相机平面；更早或更晚的 frameId 都不代表已绘制画面。
    // 先判定帧再判定运行状态：首帧尚未呈现时实例仍在 LOADING，宿主需要得到“帧未绘制”而不是状态错误。
    require(instance.graphics && instance.graphics->drawn() && instance.graphics->drawn()->id==frame_id,
        "TOUCH_FRAME_NOT_DRAWN");
    require(instance.state=="READY" || instance.state=="RUNNING" || instance.state=="PAUSED","RUNTIME_STATE_INVALID");
    const auto& drawn=*instance.graphics->drawn();
    TouchFrame frame;
    frame.world=runner.published_scene().id();frame.surface_generation=surface_generation;frame.frame_id=frame_id;
    // 单主相机档只有玩家 0 的主视口；虚拟控件需另行交付已解析的布局命中项。
    TouchViewport view;
    view.geometry.bounds=engine::Rect{{0,0},{drawn.width,drawn.height}};
    view.geometry.surface_to_local=surface_to_local;
    view.camera.viewport={drawn.width,drawn.height};
    view.plane_from_local=drawn.plane;
    frame.viewports.push_back(std::move(view));
    runner.present_touch_frame(std::move(frame));
}
void RuntimePort::touch_pointers(const std::string& runtime,const std::vector<TouchPointer>& events) {
    impl_->touch_runner(runtime).touch_pointers(events);
}
void RuntimePort::cancel_touch(const std::string& runtime,std::uint64_t generation) {
    impl_->touch_runner(runtime).cancel_touch(generation);
}
unsigned RuntimePort::advance(double elapsed,unsigned maximum) {
    require(std::isfinite(elapsed) && elapsed>=0 && maximum<=5,"INVALID_FRAME_TIME");unsigned total=0;
    for(auto& [id,instance]:impl_->instances) {
        try {
            if(instance.state=="CREATED")impl_->state(instance,"LOADING","RESOURCE_LOADING");
            if(instance.state=="LOADING" && instance.loader) {
                instance.loader->pump();if(instance.loader->ready()) {
                    instance.hz=instance.loader->bundle().at("fixedStepHz");
                    instance.world=std::make_unique<WorldRunner>(impl_->config.new_id(),instance.loader->bundle(),instance.loader->ir_blocks(),impl_->config.profile_id,impl_->config.profile_hash);
                    if(impl_->sprite_profile())instance.graphics=std::make_unique<SpriteHost>(impl_->config.epoch,id,
                        text(instance.artifact.at("artifactId")),instance.loader->bundle(),impl_->config.new_id,impl_->config.host_request);
                    if(impl_->audio_profile() || impl_->webaudio_profile())impl_->audio_bind(instance);
                    instance.loader.reset();if(!instance.graphics && !impl_->webaudio_profile())impl_->state(instance,"READY","RESOURCE_READY");
                }
            }
            if(instance.state!="RUNNING" && !instance.operation) {
                if(instance.graphics && instance.world && instance.state!="FAILED") {
                    instance.graphics->pump(*instance.world,1);
                    if(instance.state=="LOADING" && instance.graphics->ready())impl_->state(instance,"READY","RESOURCE_READY");
                }
                continue;
            }
            if(instance.state=="RUNNING") {
                if(instance.reset_clock){instance.reset_clock=false;instance.debt=0;}
                else instance.debt+=elapsed;
                require(std::isfinite(instance.debt),"RUNTIME_LAG");
                if(instance.debt>250) {
                    impl_->event(instance,"slow_frame",{{"debtMs",instance.debt},{"catchupTicks",0}});
                    auto value=diagnostic("RUNTIME_LAG");if(instance.diagnostics.size()==256)instance.diagnostics.erase(instance.diagnostics.begin());
                    instance.diagnostics.push_back(value);impl_->event(instance,"diagnostic",value);instance.world->pause();
                    instance.debt=0;instance.reset_clock=true;instance.pause_reason="runtime_lag";impl_->state(instance,"PAUSED","RUNTIME_LAG");continue;
                }
            }
            const double step=1000.0/instance.hz;unsigned completed=0;
            while(completed<maximum && (instance.operation || (instance.state=="RUNNING" && instance.debt>=step))) {
                auto receipt=instance.world->fixed_step();
                for(const auto& issue:receipt.diagnostics) {
                    auto value=diagnostic(text(issue.at("code")));if(instance.diagnostics.size()==256)instance.diagnostics.erase(instance.diagnostics.begin());
                    instance.diagnostics.push_back(value);impl_->event(instance,"diagnostic",value);
                }
                if(instance.world->state()==RunState::failed){impl_->fail(instance,"WORLD_FAILED");break;}
                require(receipt.completed,"RUNTIME_STATE_INVALID");instance.tick=receipt.next_tick;++completed;
                impl_->audio_commit(instance,receipt);
                if(instance.operation){if(++instance.operation->completed==instance.operation->requested){impl_->finish_operation(instance,"completed");break;}}
                else instance.debt-=step;
            }
            total+=completed;if(completed)impl_->event(instance,"tick_completed",{{"completedTicks",std::to_string(completed)},{"nextTick",std::to_string(instance.tick)}});
            if(instance.graphics && instance.state!="FAILED")instance.graphics->pump(*instance.world,
                instance.state=="RUNNING"?std::clamp(instance.debt/step,0.0,1.0):1.0);
            if(instance.state=="RUNNING" && instance.debt>=step)impl_->event(instance,"slow_frame",{{"debtMs",instance.debt},{"catchupTicks",completed}});
        }catch(const Error& error){impl_->fail(instance,error.code);}
    }
    return total;
}
Json RuntimePort::audio_snapshot(const std::string& runtime)const {
    const auto it=impl_->instances.find(runtime);
    require((impl_->audio_profile() || impl_->webaudio_profile()) && it!=impl_->instances.end() &&
        it->second.audio,"RUNTIME_STATE_INVALID");
    const auto& voices=*it->second.audio;Json rows=Json::array();
    static const char* names[]={"accepted","scheduled","playing","blocked","pause_requested","paused",
        "resume_requested","stop_requested","stopped","ended","failed"};
    for(const auto& voice:voices.snapshot())rows.push_back({{"voiceId",voice.voice_id},{"ordinal",std::to_string(voice.ordinal)},
        {"startTick",std::to_string(voice.start_tick)},{"startOrder",std::to_string(voice.start_order)},
        {"state",names[static_cast<std::size_t>(voice.state)]},{"evidence",voice.evidence},{"reasonCode",voice.reason},
        {"positionFrame",voice.position?Json(std::to_string(*voice.position)):Json(nullptr)},
        {"part",voice.part.empty()?Json(nullptr):Json(voice.part)},{"positionSource",voice.position_source}});
    return {{"runtimeId",runtime},{"generation",std::to_string(it->second.generation)},
        {"tick",std::to_string(it->second.tick)},{"unlocked",voices.unlocked()},{"voices",rows}};
}
std::uint64_t RuntimePort::audio_generation(const std::string& runtime)const {
    const auto it=impl_->instances.find(runtime);
    require((impl_->audio_profile() || impl_->webaudio_profile()) && it!=impl_->instances.end() &&
        it->second.audio,"RUNTIME_STATE_INVALID");
    return it->second.generation;
}
bool RuntimePort::audio_complete(const std::string& runtime,std::uint64_t generation,const Json& message) {
    const auto it=impl_->instances.find(runtime);
    require(impl_->audio_profile() || impl_->webaudio_profile(),"RUNTIME_STATE_INVALID");
    require(it!=impl_->instances.end(),"RUNTIME_STATE_INVALID");
    auto& instance=it->second;if(!instance.audio)return false;
    try{return instance.audio->complete(generation,message);}
    catch(const Error& error){impl_->fail(instance,error.code);return false;}
}
unsigned RuntimePort::pending_flags()const {
    unsigned result=0;for(const auto& [id,instance]:impl_->instances) {
        if(instance.state=="CREATED" || instance.state=="LOADING")result|=1;
        if(instance.graphics && instance.graphics->pending())result|=1;
        if(instance.state=="RUNNING" || instance.operation)result|=2;
    }
    return result;
}
void RuntimePort::lifecycle(unsigned event) {
    require(event>=1 && event<=3,"INVALID_LIFECYCLE_EVENT");
    for(auto& [id,instance]:impl_->instances) {
        instance.reset_clock=true;instance.debt=0;
        if(event==2)continue;
        InputResetReceipt reset;if(instance.world) {instance.world->discard_candidate_tick();reset=instance.world->reset_input();}
        if(event==1) {
            impl_->finish_operation(instance,"cancelled");
            if(instance.state=="RUNNING") {instance.world->pause();instance.pause_reason="host_background";impl_->state(instance,"PAUSED","HOST_BACKGROUND");}
        }
        // Schema的事件增量与ABI1.1一起登记；没有输入内容或平台对象进入事件。
        impl_->event(instance,"input_reset",{{"reason",event==1?"host_background":"focus_lost"},{"clearedSources",reset.sources},{"cancelledFutureInputs",reset.future_updates}});
    }
}
}
