// 整段 WAV 首个开发变体 whole-wav-f32le-resident-1：来源解码、加工键预像与 canonical 描述符。
// 依据 engine-wav-h1-memory.1；解码原文件与生成描述符是纯函数，安装、快照读取和宿主播放由各自入口负责。
#pragma once
#include "core/schema/value.hpp"

#include <cstdint>
#include <functional>
#include <string>
#include <string_view>

namespace gg::runtime {
struct WavPcm {
    std::uint32_t sample_rate_hz = 0, channels = 0;
    std::uint64_t frames = 0;
    // f32 little-endian、按原帧与声道交错。
    std::string pcm;
};

// 已核实的来源身份：同一快照资产行的小写 UUID 与内容摘要，以及已存 metadata_json 原字节。
struct WavCookSource {
    std::string asset_id, version_id, blob_hash, metadata_hash;
    std::string metadata;
    // 快照资产行声明的原文件字节数；H5 加工请求按十进制字符串携带，本地烹饪不依赖它。
    std::uint64_t source_bytes = 0;
};

struct WavCook {
    Json import_settings;
    WavPcm pcm;
    // 八字段规范预像的紧凑 UTF-8 字节；cookKey 是它的 SHA-256。
    std::string preimage, cook_key, buffer_key;
    Json descriptor;
};

// 严格解码 RIFF/WAVE：PCM 8/16/24/32 或 IEEE float32，1 或 2 声道，8000..192000 Hz。
// 结构或算术不符为 AUDIO_WAV_INVALID；没有对应处理器为 AUDIO_PROCESSOR_UNAVAILABLE；
// 非有限采样为 AUDIO_PCM_NONFINITE_SAMPLE；解码后逻辑驻留超过 limit 为 AUDIO_PCM_RESIDENT_LIMIT。
// 任何错误都不返回部分结果。
WavPcm decode_wav(std::string_view bytes, std::uint64_t resident_limit = 64ULL * 1024 * 1024);

// 核对实际执行的 cooker 可执行文件摘要与选定的 cookerBuild。
void check_cooker_build(std::string_view selected, std::string_view actual_executable_bytes);

// audio.default/1 与 audio.import/1 的设置投影；不符合首变体要求时为 AUDIO_IMPORT_UNSUPPORTED。
Json project_import_settings(const Json& settings);

// 完整加工：固定输入（来源与元数据摘要）→ 导入准入 → 驻留预检 → 解码 → 预像与 cookKey → 描述符。
WavCook cook_whole_wav(std::string_view cooker_build, std::string_view profile_hash,
    const WavCookSource& source, std::string_view wav, std::uint64_t resident_limit = 64ULL * 1024 * 1024);

// 读回核对：规范字节、来源身份、块次序／长度／摘要，以及由权威输入重建的预像与 cookKey。
// read 按内容摘要返回已绑定块的原始字节。
void verify_whole_cook(const Json& descriptor, const WavCookSource& source,
    std::string_view cooker_build, std::string_view profile_hash,
    const std::function<std::string(const std::string&)>& read);
}