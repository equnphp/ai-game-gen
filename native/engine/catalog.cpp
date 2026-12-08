// 合同来自构建时嵌入资源，游戏包不能用项目文件替换验证器的指令定义。
#include "engine/catalog.hpp"
#include "contracts.hpp"
#include <algorithm>
#include <set>
namespace gg::contracts {
// 编译、校验和装载选用同一份冻结目录；作者图的编译子集只嵌入原生编译器。
const Json& graph_ir_1_3() {static const auto value=parse(graph_ir_13_json,1048576);return value;}
const Json& graph2_nodes() {static const auto value=parse(graph2_catalog_json,1048576);return value;}
std::string graph2_nodes_hash() {static const auto value=hash(graph2_nodes().dump());return value;}
const Json& runtime_bundle_1_1() {static const auto value=parse(bundle_11_json,1048576);return value;}
const Json& sprite_host_schema() {static const auto value=parse(sprite_host_json,1048576);return value;}
const Json& audio_host_schema() {static const auto value=parse(audio_host_json,1048576);return value;}
#ifdef GG_HAS_GRAPH2_AUTHOR_SCHEMA
const Json& graph2_compile_schema() {static const auto value=parse(graph2_compile_json,1048576);return value;}
#endif
const Json& graph_nodes() {static const auto value=parse(graph_node_catalog,1048576);return value;}
const Json& graph_ir() {static const auto value=parse(graph_ir_schema,1048576);return value;}
const Json& runtime_bundle() {static const auto value=parse(runtime_bundle_schema,1048576);return value;}
const Json& runtime_resources() {static const auto value=parse(runtime_host_resource_schema,1048576);return value;}
const Json& runtime_port(const std::string& version) {
    if(version=="1.0"){static const auto value=parse(runtime_port_1_0_schema,2097152);return value;}
    require(version=="1.1","PROTOCOL_VERSION_UNSUPPORTED");static const auto value=parse(runtime_port_1_1_schema,2097152);return value;
}
std::string graph_nodes_hash() {static const auto value=hash(graph_nodes().dump());return value;}
std::string graph_ir_hash() {static const auto value=hash(graph_ir().dump());return value;}
bool native_st01_profile(const std::string& profile) {
    if(!profile.starts_with("gg-native-st01-preview-"))return false;
#if defined(_WIN32) && defined(__aarch64__)
    constexpr auto expected="gg-native-st01-preview-windows-arm64-1";
#elif defined(_WIN32) && defined(__x86_64__)
    constexpr auto expected="gg-native-st01-preview-1";
#elif defined(__linux__) && !defined(__ANDROID__) && defined(__aarch64__)
    constexpr auto expected="gg-native-st01-preview-linux-arm64-1";
#elif defined(__linux__) && !defined(__ANDROID__) && defined(__x86_64__)
    constexpr auto expected="gg-native-st01-preview-linux-x64-1";
#else
    constexpr auto expected="";
#endif
    require(profile==expected,"BUNDLE_PROFILE_MISMATCH");return true;
}
std::string physics_profile_hash() {
#ifdef GG_PHYSICS_DEV_HASH
    return GG_PHYSICS_DEV_HASH;
#else
    return {};
#endif
}
std::string audio_profile_hash() {
#ifdef GG_AUDIO_DEV_HASH
    return GG_AUDIO_DEV_HASH;
#else
    return {};
#endif
}
// 精灵动画开发档的 profileHash 来自受控构建的安装绑定；没有绑定时为空，入口关闭。
std::string sprite_anim_profile_hash() {
#ifdef GG_SPRITE_ANIM_DEV_HASH
    return GG_SPRITE_ANIM_DEV_HASH;
#else
    return {};
#endif
}
BundleProfile check_bundle_profile(const Json& bundle,const std::string& profile,const std::string& profile_hash,
    const std::set<std::string>* derived_ir_capabilities) {
    require(bundle.is_object() && bundle.contains("bundleFormat"),"INVALID_MESSAGE");
    const bool mixed=native_st01_profile(profile);
    // APK 主触点开发档复用同一 Quad80/SpriteHost 与 Bundle1.2 路线。
    const bool sprites=profile=="gg-wasm32-graph1-sprite-png-dev-1" || profile=="gg-wasm32-apk-main-touch-dev-1";
    const bool physics=profile=="gg-native-physics-box2d-dev-1";
    const bool audible=profile=="gg-native-audio-pcm-dev-1";
    const bool animated=profile=="gg-native-sprite-anim-dev-1";
    // H5 整段 PCM 开发档：WASM 侧 WebAudio 路线，宿主 IO 音频 dispatcher 使用的包校验。
    const bool webaudio=profile=="gg-wasm32-graph1-webaudio-pcm-dev-1";
    if(physics || sprites || audible || animated || webaudio) {
        require(bundle.at("bundleFormat")=="gg-runtime-bundle-1.2","BUNDLE_PROFILE_MISMATCH");
        static const auto schema=parse(bundle_12_json,1048576);
        schema_check(bundle,schema);
        const auto& registry=bundle.at("schemaCatalogHash");
        require(registry=="sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec" ||
            ((physics || audible) && registry=="sha256:4f092310d60ece922e68d4d52c62160d74088fa0dbd9e78803bbfc921f386e79"),
            "BUNDLE_PROFILE_MISMATCH");
        std::set<std::string> supported;
        if(animated) {
            // 基础包仍是冻结的 Bundle1.2 精灵路线：能力只含 quad80 渲染，有 Graph1 时再加基础图能力；
            // 音频为空与块用途沿下面的通用检查，动画计划走独立封套。
            require(!sprite_anim_profile_hash().empty() && profile_hash==sprite_anim_profile_hash(),"BUNDLE_PROFILE_MISMATCH");
            supported={"render.webgl1.quad80.v1"};
            if(!bundle.at("graphs").empty())supported.insert("graph1.base.v1");
        } else if(physics){
            require(!physics_profile_hash().empty() && profile_hash==physics_profile_hash(),"BUNDLE_PROFILE_MISMATCH");
            supported={"physics.box2d.core.v1"};
            if(!bundle.at("graphs").empty())supported.insert("graph1.base.v1");
            require(bundle.at("audio").at("buses").empty() && bundle.at("render").at("textures").empty() &&
                bundle.at("render").at("bindings").empty() && bundle.at("assets").empty(),"BUNDLE_CAPABILITY_MISMATCH");
        }else if(audible) {
            // 整段 WAV 首变体：单一 master、非流式 F32、无渲染目标；图形与音频能力按实际内容登记。
            require(!audio_profile_hash().empty() && profile_hash==audio_profile_hash(),"BUNDLE_PROFILE_MISMATCH");
            const auto& audio=bundle.at("audio");
            require(audio.at("profileId")=="gg-audio-io-1" && audio.at("masterBusId")=="master" &&
                audio.at("buses").empty() && audio.at("listenerEntityId").is_null() &&
                !audio.at("buffers").empty() && !audio.at("sources").empty(),"BUNDLE_CAPABILITY_MISMATCH");
            require(bundle.at("render").at("textures").empty() && bundle.at("render").at("bindings").empty(),
                "BUNDLE_CAPABILITY_MISMATCH");
            supported={"audio.io.v1"};
            if(!bundle.at("graphs").empty())supported.insert("graph1.base.v1");
            supported.insert("audio.source.play.v1");
        }else if(webaudio) {
            // H5 整段 PCM 开发档：公开 E/H1 registry；能力精确等于已验证 IR 派生能力并集 ∪ {audio.io.v1, host.io.1.1}。
            supported={"audio.io.v1","host.io.1.1"};
            if(!bundle.at("graphs").empty())supported.insert("graph1.base.v1");
            const auto declared=bundle.at("requiredCapabilities").get<std::set<std::string>>();
            if(derived_ir_capabilities) {
                // 装载层已逐块校验 IR：普通 Graph1 派生 graph1.base.v1，AUDIO_PLAY 指令派生
                // audio.source.play.v1，包层声明必须与并集加基础能力精确一致（不靠声明自证）。
                auto expected=*derived_ir_capabilities;
                expected.insert("audio.io.v1");expected.insert("host.io.1.1");
                require(declared==expected,"BUNDLE_CAPABILITY_MISMATCH");
            }else{
                // manifest 只能推导「有无图」：先收紧声明形状，play.v1 只允许有图包声明；
                // 与实际 AUDIO_PLAY 指令的对应由世界装载的逐块 IR 校验兜底（传入派生并集后精确强制）。
                if(declared.contains("audio.source.play.v1")) {
                    require(!bundle.at("graphs").empty(),"BUNDLE_CAPABILITY_MISMATCH");
                    supported.insert("audio.source.play.v1");
                }
                require(declared==supported,"BUNDLE_CAPABILITY_MISMATCH");
            }
            // 音频：单一 master、无自定义总线、非流式 F32；render 保持 Schema 合法空值形状。
            const auto& audio=bundle.at("audio");
            require(audio.at("profileId")=="gg-audio-io-1" && audio.at("masterBusId")=="master" &&
                audio.at("buses").empty() && audio.at("listenerEntityId").is_null(),"BUNDLE_CAPABILITY_MISMATCH");
            for(const auto& row:audio.at("buffers")) {
                const auto& descriptor=row.at("descriptor");
                require(descriptor.at("descriptorVersion")=="gg-audio-pcm-1" &&
                    descriptor.at("format")=="f32le_interleaved" && descriptor.at("stream")==false,
                    "BUNDLE_CAPABILITY_MISMATCH");
            }
            require(bundle.at("render").at("textures").empty() && bundle.at("render").at("bindings").empty(),
                "BUNDLE_CAPABILITY_MISMATCH");
        }else supported={"graph1.base.v1","host.io.1.1","render.webgl1.quad80.v1"};
        if(audible) {
            // 声明的能力只能是实际内容对应的子集，且必须包含音频 IO。
            const auto declared=bundle.at("requiredCapabilities").get<std::set<std::string>>();
            require(declared.contains("audio.io.v1") && std::ranges::includes(supported,declared),"BUNDLE_CAPABILITY_MISMATCH");
        } else if(!webaudio) require(bundle.at("requiredCapabilities").get<std::set<std::string>>()==supported &&
            bundle.at("audio").at("buffers").empty() && bundle.at("audio").at("sources").empty() &&
            bundle.at("audio").at("listenerEntityId").is_null(),"BUNDLE_CAPABILITY_MISMATCH");
        for(const auto& block:bundle.at("blocks")) {
            const auto& purpose=block.at("purpose");
            if(physics)require(purpose=="graph_ir","BUNDLE_CAPABILITY_MISMATCH");
            require(purpose=="asset" || purpose=="texture_pixels" || purpose=="graph_ir" ||
                (audible && purpose=="audio_pcm") || (webaudio && purpose=="audio_pcm"),"BUNDLE_CAPABILITY_MISMATCH");
        }
    } else {
        require(bundle.at("bundleFormat")==(mixed?"gg-runtime-bundle-1.1":"gg-runtime-bundle-1"),"BUNDLE_PROFILE_MISMATCH");
        schema_check(bundle,mixed?runtime_bundle_1_1():runtime_bundle());
    }
    require(content_hash(profile_hash) && bundle.at("runtimeProfileId")==profile &&
        bundle.at("runtimeProfileHash")==profile_hash && bundle.at("catalogHash")==
        (mixed?graph2_nodes_hash():graph_nodes_hash()),"BUNDLE_PROFILE_MISMATCH");
    if(physics)return BundleProfile::physics_dev;
    if(audible)return BundleProfile::audio_dev;
    if(animated)return BundleProfile::sprite_anim_dev;
    if(webaudio)return BundleProfile::webaudio_dev;
    if(sprites)return BundleProfile::sprite_png;
    return mixed?BundleProfile::mixed_st01:BundleProfile::graph1;
}
std::string animation_track_registry_hash() {
    static const std::string value=hash(parse(animation_tracks_json,1048576).dump());
    return value;
}
}
