// 首个整段 WAV 的正式来源路由：从已保留快照读音源，经真实 cooker 登记派生 PCM。
// 依据 wav-cooker-source-admission.1 与 h5-webaudio-native-export.1；快照保留、资产归属与只读范围由 SnapshotReadPort 核对。
#pragma once
#include "artifact/build.hpp"
#include "engine/audio_wav.hpp"
#include <set>

namespace gg::artifact::audio_wav {
// 同一条来源闭包与 Bundle 降低服务两条档位；档位由调用方的安装绑定决定，不从工程里解析。
inline constexpr auto native_profile = "gg-native-audio-pcm-dev-1";
inline constexpr auto h5_profile = "gg-wasm32-graph1-webaudio-pcm-dev-1";
struct Binding {
    std::string profile_hash, cooker_build;
    std::string profile_id = native_profile;
};
using Cook = std::function<runtime::WavCook(std::string_view cooker_build, std::string_view profile_hash,
                                           const runtime::WavCookSource& source, std::string_view wav)>;
struct Output { BundleOutput bundle; Json source_closure; };
// 音频包声明的能力：已验证 IR 能力的并集加音频档必需的 audio.io.v1，升序去重；
// H5 WebAudio 档还必须带宿主 IO 1.1。放在头文件里内联，包层能力的测试不必链接 Core。
inline Json required_capabilities(const std::set<std::string>& verified, bool host_io = false) {
    std::set<std::string> merged = verified;
    merged.insert("audio.io.v1");
    if (host_io) merged.insert("host.io.1.1");
    Json array = Json::array();
    for (const auto& value : merged) array.push_back(value);
    return array;
}
// H5 路线的预检结果：只收集来源闭包与有界诊断，不调用 cooker，也不写任何目录。
struct Survey {
    Json documents = Json::array(), assets = Json::array(), diagnostics = Json::array();
    std::map<std::string, std::set<std::string>> roles;
};
// 入口场景由调用方按固定快照给出；两条档位都只要求快照用途是 game_export。
Survey survey_snapshot(SnapshotReadPort& source, const std::string& settings_id, const std::string& scene_id,
                       const Binding& binding, const std::function<void()>& checkpoint);
Output compile_snapshot(SnapshotReadPort& source, const std::string& settings_id, const std::string& scene_id,
                        const Binding& binding, const Cook& cook, const std::function<void()>& checkpoint);
}
