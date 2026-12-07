// 首个整段 WAV 的正式来源路由：从已保留快照读音源，经真实 cooker 登记派生 PCM。
// 依据 wav-cooker-source-admission.1；快照保留、资产归属与只读范围由 SnapshotReadPort 核对。
#pragma once
#include "artifact/build.hpp"
#include "engine/audio_wav.hpp"
#include <set>

namespace gg::artifact::audio_wav {
inline constexpr auto profile = "gg-native-audio-pcm-dev-1";
struct Binding { std::string profile_hash, cooker_build; };
using Cook = std::function<runtime::WavCook(std::string_view cooker_build, std::string_view profile_hash,
                                           const runtime::WavCookSource& source, std::string_view wav)>;
struct Output { BundleOutput bundle; Json source_closure; };
// 音频包声明的能力：已验证 IR 能力的并集加音频档必需的 audio.io.v1，升序去重。
// 放在头文件里内联，包层能力的测试不必链接 Core。
inline Json required_capabilities(const std::set<std::string>& verified) {
    std::set<std::string> merged = verified;
    merged.insert("audio.io.v1");
    Json array = Json::array();
    for (const auto& value : merged) array.push_back(value);
    return array;
}
// 入口场景由调用方按固定快照给出；音频开发档不绑定导出目标，只要求快照用途是 game_export。
Output compile_snapshot(SnapshotReadPort& source, const std::string& settings_id, const std::string& scene_id,
                        const Binding& binding, const Cook& cook, const std::function<void()>& checkpoint);
}
