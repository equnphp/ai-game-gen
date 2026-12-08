// FFI不让异常跨越Rust；结果槽在业务调用前预留，发布成功后不再改变已知结果。
#include "artifact/gg_artifact_v1.h"
#include "artifact/build.hpp"
#include "artifact/h5/bridge.h"
#include "artifact/apk/bridge.h"
#include "artifact/apk/prepare.hpp"
#include "artifact/h5/webaudio_compile.hpp"
#include "platform/platform.hpp"
#include "contracts.hpp"
#if defined(__linux__)
#include <sqlite3.h>
#endif
#include <atomic>
#include <cstring>
#include <optional>
namespace {
const gg::Json& contract(){static const auto value=gg::parse(gg::artifact_bridge_schema,1048576);return value;}
void check(const gg::Json& value,const char* definition) {
    gg::Json schema={{"$ref",std::string("#/$defs/")+definition},{"$defs",contract().at("$defs")}};gg::schema_check(value,schema);
}
}
struct GgaContext {
    std::atomic_bool cancelled=false;
    gg::RootGrant root;
    std::unique_ptr<gg::ProjectLocation> location;
    std::shared_ptr<void> read_fence;
    gg::Store store;
    std::unique_ptr<gg::Transaction> transaction;
    std::unique_ptr<gg::SnapshotReadPort> source;
    std::string artifact_root,settings,result;
    std::optional<gg::artifact::BuildPlan> plan;
    // APK 主视口首片：首次 submit 前绑定一次同代安装身份，之后该 context 只服务这一条路线。
    std::optional<gg::artifact::apk_webview::Binding> apk;
    GgapkBrokerV1 apk_broker{};
    // 正常安装路线使用 v2：把同一保留快照的 Settings2 原字节一并交给宿主 Cook。v1/v2 同一 context 只绑定其一。
    GgapkPngBrokerV2 apk_png_broker{};
    bool apk_png_v2=false;
    bool route_started=false;
#ifdef GG_AUDIO_DEV
    // H5 WebAudio 私有路线：首次 submit 前绑定一次，之后该 context 只服务这一条路线。
    std::optional<gg::artifact::h5_webaudio::Binding> webaudio;
    Ggh5WebaudioBrokerV1 webaudio_broker{};
    bool submit_started=false;
#endif
    bool submitting=false;
    struct Receipt {std::string digest,result;};
    std::map<std::string,Receipt> receipts;
    std::size_t cached_bytes=0;
    bool failed=false;
    explicit GgaContext(const gg::Json& config):root(gg::text(config.at("projectRootUtf8"))),artifact_root(gg::text(config.at("privateArtifactRootUtf8"))) {
        location=root.current_project_read_only();location->verify();
        // 锁先于SQLite连接取得、后于连接析构释放；独立SDK入口同样遵守维护栅栏。
        read_fence=location->maintenance_fence(false);
        store.open(location->database,false,true);store.verify_structure();
        transaction=std::make_unique<gg::Transaction>(store,gg::Transaction::Access::read);
        source=std::make_unique<gg::SnapshotReadPort>(store,config.at("snapshot"),gg::text(config.at("consumerId")),[this]{checkpoint();});
        settings=gg::text(store.scalar("SELECT settings_document_id FROM project WHERE singleton=1"));
        // 仅验证native宿主提供的私有根，不在open创建产物或用户目录。
        gg::RootGrant artifact_grant(artifact_root);
    }
    void checkpoint(){gg::require(!cancelled.load(std::memory_order_relaxed),"CANCELLED");location->verify();}
};
uint32_t gga_abi_version(){return 0x00010000;}
#if defined(__linux__)
// 与 Core 的 Linux 和 Android 私有探针配对，确认 Artifact 使用同一 SQLite 实例。
extern "C" GGA_API uintptr_t gga_sqlite_provider_identity(void) {
    return reinterpret_cast<uintptr_t>(&sqlite3_libversion_number);
}
#endif
int32_t gga_open(const void* utf8,uint32_t size,GgaContext** output) {
    if(!output)return -1;*output=nullptr;if(!utf8 || size==0 || size>2097152)return -1;
    try {const auto config=gg::parse({static_cast<const char*>(utf8),size});check(config,"openConfig");
        *output=new GgaContext(config);return 0;
    }catch(const std::bad_alloc&){return -4;}
    catch(const gg::Error& error){return error.code=="UNSUPPORTED_SCHEMA"?-5:-3;}
    catch(const gg::Json::exception&){return -1;}
    catch(...){return -6;}
}
static int32_t submit_route(GgaContext* context,const void* utf8,uint32_t size,bool h5,bool apk=false) {
    if(!context)return -1;
    // APK 路线沿用 H5 的独立消息包络与来源闭包回执。
    h5=h5 || apk;context->route_started=true;
    // broker 在 owner 线程同步执行，不得重新进入同一结果槽。
    if(context->submitting)return -2;
#ifdef GG_AUDIO_DEV
    context->submit_started=true;
#endif
    if(!utf8 || size==0 || size>2097152)return -1;
    if(context->failed)return -6;if(!context->result.empty())return -2;
    context->submitting=true;
    struct SubmitGuard {
        bool& active;
        ~SubmitGuard(){active=false;}
    } guard{context->submitting};
    gg::Json request;bool accepted=false;std::string id;
    try {
        request=gg::parse({static_cast<const char*>(utf8),size});
        if(h5 && request.is_object() && request.value("method",gg::Json(nullptr))=="prepare") {
            // 独立路由的 prepare 只复用消息包络；六个选项在 H5 源选择时闭合校验。
            gg::require(request.size()==4 && request.value("protocolVersion",gg::Json(nullptr))=="1.0" &&
                request.contains("params") && request.at("params").is_object() && request.contains("requestId") &&
                request.at("requestId").is_string() && gg::uuid(gg::text(request.at("requestId"))),"INVALID_MESSAGE");
        } else check(request,"request");
        id=gg::text(request.at("requestId"));
        const bool audio_route=h5 && request.is_object() && request.contains("params") && request.at("params").is_object() &&
            request.at("params").value("targetRulesetHash",gg::Json(nullptr))==gg::artifact::h5_webaudio::target_ruleset_hash;
        // 没有安装绑定的 context 拒绝音频路线，不能退回静态档产出静音包。
        // 请求空间按路线分开：同一 requestId 在不同路线或不同正文下视为冲突。
#ifdef GG_AUDIO_DEV
        if(audio_route && !context->webaudio)throw gg::Error("AUDIO_ROUTE_UNBOUND");
        if(!h5 && context->webaudio)throw gg::Error("TARGET_PROFILE_UNSUPPORTED");
        const auto digest=gg::hash(std::string(h5?(context->webaudio?"h5-webaudio-v1/":"h5-v1/"):"")+request.dump());
#else
        if(audio_route)throw gg::Error("AUDIO_ROUTE_UNBOUND");
        const auto digest=gg::hash(std::string(h5?"h5-v1/":"")+request.dump());
#endif
        if(context->receipts.contains(id)) {
            gg::require(context->receipts.at(id).digest==digest,"REQUEST_ID_CONFLICT");context->result=context->receipts.at(id).result;return 0;
        }
        gg::require(context->receipts.size()<1024,"REQUEST_CACHE_FULL");
        // 登记与结果缓冲均在可能发布文件之前分配。发布后的回执复制不会再申请内存。
        auto [entry,inserted]=context->receipts.emplace(id,GgaContext::Receipt{digest,{}});
        accepted=true;context->checkpoint();
        gg::Json data;
        if(request.at("method")=="prepare") {
            if(apk) {
                // 预检由 C++ Artifact 执行：阻断项以 error 级诊断随 Plan 返回，ok 仍为 true。
                gg::require(context->apk.has_value(),"APK_ROUTE_UNBOUND");
                auto next=gg::artifact::apk_webview::prepare(*context->source,context->settings,request.at("params"),*context->apk,[context]{context->checkpoint();});
                data={{"planId",next.id},{"planHash",next.hash},{"snapshot",context->source->reference()},{"options",request.at("params")},
                    {"sourceClosure",next.h5_closure},{"sourceClosureHash",gg::hash(next.h5_closure.dump())},
                    {"compilerBuild",next.h5_closure.at("compilerBuild")},{"diagnostics",next.diagnostics}};
                context->plan=std::move(next);
            } else {
#ifdef GG_AUDIO_DEV
            if(h5 && context->webaudio) {
                // 已绑定 context 只接受音频安装行的规则集；六字段在私有预检里闭合校验。
                gg::require(request.at("params").value("targetRulesetHash",gg::Json(nullptr))==gg::artifact::h5_webaudio::target_ruleset_hash,"TARGET_PROFILE_UNSUPPORTED");
                auto next=gg::artifact::h5_webaudio::prepare(*context->source,context->settings,request.at("params"),*context->webaudio,[context]{context->checkpoint();});
                data={{"planId",next.id},{"planHash",next.hash},{"snapshot",context->source->reference()},{"options",request.at("params")},
                    {"sourceClosure",next.h5_closure},{"sourceClosureHash",gg::hash(next.h5_closure.dump())},
                    {"compilerBuild",gg::artifact::compiler_build},{"diagnostics",next.diagnostics}};
                context->plan=std::move(next);
            } else {
#endif
            auto prepare=h5?gg::artifact::prepare_h5:gg::artifact::prepare;
            auto next=prepare(*context->source,context->settings,request.at("params"),[context]{context->checkpoint();});
            data={{"planId",next.id},{"planHash",next.hash},{"snapshot",context->source->reference()},{"options",request.at("params")},{"diagnostics",next.diagnostics}};
            if(h5) {
                data["sourceClosure"]=next.h5_closure;data["sourceClosureHash"]=gg::hash(next.h5_closure.dump());
                data["compilerBuild"]=gg::artifact::compiler_build;
            }
            context->plan=std::move(next);
#ifdef GG_AUDIO_DEV
            }
#endif
            }
        } else {
            const auto& params=request.at("params");gg::require(context->plan && context->plan->id==gg::text(params.at("planId")) && context->plan->hash==gg::text(params.at("planHash")),"PLAN_MISMATCH");
            gg::require(h5==!context->plan->h5_closure.is_null(),"PLAN_MISMATCH");
            // 音频计划只认同一 context 的绑定与 broker；其它计划沿用原编译入口。
#ifdef GG_AUDIO_DEV
            const bool audio=h5 && context->plan->h5_closure.at("format")==gg::artifact::h5_webaudio::input_format;
#else
            const bool audio=false;
#endif
            gg::Json manifest;std::string source_result,source_result_hash;std::map<std::string,std::string> blocks;
            if(apk) {
                // APK 首片：同一 Quad80/SpriteHost 编译路径，PNG 加工经宿主 broker 同步完成。
                gg::require(context->apk.has_value(),"APK_ROUTE_UNBOUND");
                auto compiled=gg::artifact::apk_webview::compile(*context->source,context->settings,*context->plan,*context->apk,
                    context->apk_png_v2 ? gg::artifact::apk_webview::broker_cook_v2(context->apk_png_broker)
                        : gg::artifact::apk_webview::broker_cook(context->apk_broker),[context]{context->checkpoint();});
                manifest=std::move(compiled.bundle.manifest);blocks=std::move(compiled.bundle.blocks);
                // 来源闭包封存为 source-result.json：投影阶段按 sourceResultHash 核对实际工件的来源。
                source_result=compiled.source_closure.dump();source_result_hash=gg::hash(source_result);
            } else if(audio) {
#ifdef GG_AUDIO_DEV
                gg::require(context->webaudio.has_value(),"AUDIO_ROUTE_UNBOUND");
                auto compiled=gg::artifact::h5_webaudio::compile(*context->source,context->settings,*context->plan,*context->webaudio,
                    context->webaudio_broker,[context]{context->checkpoint();});
                manifest=std::move(compiled.bundle.manifest);blocks=std::move(compiled.bundle.blocks);
                source_result=compiled.source_result.dump();source_result_hash=gg::hash(source_result);
#else
                throw gg::Error("AUDIO_ROUTE_UNBOUND");
#endif
            } else {
                auto compiled=gg::artifact::compile(*context->source,context->settings,*context->plan,[context]{context->checkpoint();});
                manifest=std::move(compiled.manifest);blocks=std::move(compiled.blocks);
            }
            const auto artifact=gg::random_uuid(),raw=manifest.dump(),hash=gg::hash(raw);
            std::uint64_t total=raw.size();for(const auto& [key,bytes]:blocks)total+=bytes.size();
            // ArtifactRef大小为manifest与资源块总字节数，ready控制文件不属于内容清单。
            data={{"artifact",{{"artifactId",artifact},{"contentHash",hash},{"manifestHash",hash},{"bytes",std::to_string(total)},{"kind","runtime_bundle"}}},{"diagnostics",gg::Json::array()}};
            if(audio || apk)data["sourceResultHash"]=source_result_hash;
            auto reply=gg::Json{{"protocolVersion","1.0"},{"requestId",id},{"ok",true},{"data",data}}.dump();
            gg::require(reply.size()<=8388608-context->cached_bytes,"REQUEST_CACHE_FULL");
            entry->second.result.reserve(reply.size());context->result.reserve(reply.size());
            gg::ArtifactOutput output(context->artifact_root,artifact);
            for(const auto& [key,bytes]:blocks){context->checkpoint();output.block(key,bytes);}
            // 来源结果先于 ready 标记写稳；标记发布后工件与控制文件一起可见。
            if(audio || apk){context->checkpoint();output.source_result(source_result,source_result_hash);}
            context->checkpoint();output.publish(raw);
            entry->second.result=reply;context->result=reply;context->cached_bytes+=reply.size();return 0;
        }
        auto reply=gg::Json{{"protocolVersion","1.0"},{"requestId",id},{"ok",true},{"data",data}}.dump();
        gg::require(reply.size()<=8388608-context->cached_bytes,"REQUEST_CACHE_FULL");entry->second.result=reply;context->cached_bytes+=reply.size();context->result=std::move(reply);return 0;
    }catch(const std::bad_alloc&){context->failed=true;return -4;}
    catch(const gg::Error& error) {
        try {
            if(id.empty())return -1;
            auto reply=gg::Json{{"protocolVersion","1.0"},{"requestId",id},{"ok",false},{"error",{{"code",error.code},{"messageKey","artifact."+error.code},
                {"outcome",accepted?"known_failure":"not_submitted"},{"retryable",false},{"diagnostics",gg::Json::array()}}}}.dump();
            if(accepted) {
                gg::require(reply.size()<=8388608-context->cached_bytes,"REQUEST_CACHE_FULL");
                context->receipts.at(id).result=reply;context->cached_bytes+=reply.size();
            }
            context->result=std::move(reply);return 0;
        }catch(...){context->failed=true;return -6;}
    }catch(const gg::Json::exception&){context->failed=true;return -1;}
    catch(...){context->failed=true;return -6;}
}
int32_t gga_submit(GgaContext* context,const void* utf8,uint32_t size) {
    return submit_route(context,utf8,size,false);
}
int32_t ggapk_bind_v1(GgaContext* context,const void* utf8,uint32_t n,const GgapkBrokerV1* broker) {
    // 布局、版本与函数指针先核；绑定不使用消息结果槽，失败不改变 context 状态。
    if(!context || !utf8 || n==0 || n>65536 || !broker || broker->size!=sizeof(GgapkBrokerV1) ||
        broker->version!=1 || !broker->cook)return GGAPK_BIND_INVALID;
    // 只允许在首次 submit 前绑定一次。复制函数表，宿主继续持有 user 指向的状态。
    if(context->apk || context->route_started)return GGAPK_BIND_ALREADY_BOUND;
    try {
        context->apk.emplace(gg::artifact::apk_webview::parse_binding(std::string_view(static_cast<const char*>(utf8),n)));
        context->apk_broker=*broker;
        return GGAPK_BIND_OK;
    }catch(const gg::Error&){return GGAPK_BIND_REJECTED;}
    catch(const gg::Json::exception&){return GGAPK_BIND_REJECTED;}
    catch(const std::bad_alloc&){return GGAPK_BIND_NO_MEMORY;}
    catch(...){return GGAPK_BIND_REJECTED;}
}
int32_t ggapk_bind_v2(GgaContext* context,const void* utf8,uint32_t n,const GgapkPngBrokerV2* broker) {
    // 布局、版本与函数指针先核；绑定不使用消息结果槽，失败不改变 context 状态。
    if(!context || !utf8 || n==0 || n>65536 || !broker || broker->size!=sizeof(GgapkPngBrokerV2) ||
        broker->version!=2 || !broker->cook)return GGAPK_BIND_INVALID;
    if(context->apk || context->route_started)return GGAPK_BIND_ALREADY_BOUND;
    try {
        context->apk.emplace(gg::artifact::apk_webview::parse_binding(std::string_view(static_cast<const char*>(utf8),n)));
        context->apk_png_broker=*broker;
        context->apk_png_v2=true;
        return GGAPK_BIND_OK;
    }catch(const gg::Error&){return GGAPK_BIND_REJECTED;}
    catch(const gg::Json::exception&){return GGAPK_BIND_REJECTED;}
    catch(const std::bad_alloc&){return GGAPK_BIND_NO_MEMORY;}
    catch(...){return GGAPK_BIND_REJECTED;}
}
int32_t ggapk_submit_v1(GgaContext* context,const void* utf8,uint32_t size) {
    return submit_route(context,utf8,size,false,true);
}
int32_t ggh5_webaudio_bind_v1(GgaContext* context,const void* utf8,uint32_t n,const Ggh5WebaudioBrokerV1* broker) {
#ifndef GG_AUDIO_DEV
    // 未编入音频开发档的产物桥没有这条路线：绑定一律拒绝，签名保留给宿主发现。
    (void)context;(void)utf8;(void)n;(void)broker;return GGH5_WEBAUDIO_BIND_REJECTED;
#else
    // 布局、版本与函数指针先核；绑定不使用消息结果槽，失败不改变 context 状态。
    if(!context || !utf8 || n==0 || n>65536 || !broker || broker->size!=sizeof(Ggh5WebaudioBrokerV1) ||
        broker->version!=1 || !broker->cook)return GGH5_WEBAUDIO_BIND_INVALID;
    // 只允许在首次 submit 前绑定一次。复制函数表，宿主继续持有 user 指向的状态。
    if(context->webaudio || context->submit_started)return GGH5_WEBAUDIO_BIND_ALREADY_BOUND;
    try {
        context->webaudio.emplace(gg::artifact::h5_webaudio::parse_binding(std::string_view(static_cast<const char*>(utf8),n)));
        context->webaudio_broker=*broker;
        return GGH5_WEBAUDIO_BIND_OK;
    }catch(const gg::Error&){return GGH5_WEBAUDIO_BIND_REJECTED;}
    catch(const gg::Json::exception&){return GGH5_WEBAUDIO_BIND_REJECTED;}
    catch(const std::bad_alloc&){return GGH5_WEBAUDIO_BIND_NO_MEMORY;}
    catch(...){return GGH5_WEBAUDIO_BIND_REJECTED;}
#endif
}
int32_t ggh5_submit_v1(GgaContext* context,const void* utf8,uint32_t size) {
    return submit_route(context,utf8,size,true);
}
uint32_t gga_result_size(GgaContext* context){return context?static_cast<uint32_t>(context->result.size()):0;}
int32_t gga_result_copy(GgaContext* context,void* output,uint32_t capacity) {
    if(!context || !output || context->result.empty() || capacity<context->result.size())return -1;
    std::memcpy(output,context->result.data(),context->result.size());return static_cast<int32_t>(context->result.size());
}
void gga_result_release(GgaContext* context){if(context)context->result.clear();}
int32_t gga_cancel(GgaContext* context){if(!context)return -1;context->cancelled.store(true,std::memory_order_relaxed);return 0;}
void gga_close(GgaContext* context){if(context && !context->submitting)delete context;}
