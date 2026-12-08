// H5 WebAudio 私有路线：固定快照预检、经宿主 broker 的整段 WAV 加工与来源结果。
// 依据 h5-webaudio-native-export.1；不扩展公共 GGA，不读写用户指定目录，发布由 ArtifactOutput 完成。
#pragma once
#include "artifact/audio/wav_compile.hpp"
#include "artifact/h5/bridge.h"
namespace gg::artifact::h5_webaudio {
inline constexpr auto route_id = "gg-h5-graph1-webaudio-pcm.dev.1";
inline constexpr auto layout = "gg-h5-static-graph1-webaudio-pcm-dev/1";
inline constexpr auto target_ruleset_hash = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074";
inline constexpr auto input_format = "gg-h5-webaudio-source-input/1";
inline constexpr auto result_format = "gg-h5-webaudio-source-result/1";
struct Binding {
    std::string route, ruleset, installation, build_binding, compiler_build, profile_hash, cooker_build;
    audio_wav::Binding audio; // profile_id 固定为 H5 档
};
// 解析并核对安装行：键恰好七个，路线与规则集为固定值，编译身份等于本 DLL 编入值。
Binding parse_binding(std::string_view utf8);
// 预检只产生有界诊断与来源闭包；diagnostics 非空禁止 execute。
BuildPlan prepare(SnapshotReadPort&, const std::string& settings_id, const Json& options, const Binding&,
                  const std::function<void()>& checkpoint);
struct Compiled {
    BundleOutput bundle;
    Json source_result;
};
// execute：经 broker 同步加工，复核投影回 prepare 闭包的字节相等后返回来源结果。
Compiled compile(SnapshotReadPort&, const std::string& settings_id, const BuildPlan&, const Binding&,
                 const Ggh5WebaudioBrokerV1&, const std::function<void()>& checkpoint);
}
