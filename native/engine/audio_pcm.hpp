// Bundle 1.2 的已加工 PCM 资源候选。调用方在校验包和运行配置后提供同一 Artifact 的只读入口。
#pragma once
#include "core/schema/value.hpp"

#include <map>

namespace gg::runtime {
// 返回至多 max_bytes；只有绑定块到达 EOF 时可返回空串（包括 offset 等于块大小）。
using AudioArtifactRead = std::function<std::string(const std::string& hash,
    std::uint64_t offset, std::size_t max_bytes)>;

struct AudioPcmResources {
    std::map<std::string, Json> descriptors;
    std::map<std::string, std::string> pcm_blocks;
    std::uint64_t resident_bytes = 0;
};

// 先核对完整资源表并预留逻辑驻留预算，再读取和核验实际字节；全部通过才返回。
// verified_originals 给出加载器已逐块核过长度与摘要的原始资产（摘要到长度）；命中的原始块不再重复读取，
// 只核对长度一致。其余原始块仍通过 read 完整重读并核摘要。
AudioPcmResources bind_audio_pcm(const Json& bundle, const AudioArtifactRead& read,
    std::uint64_t resident_limit = 64ULL * 1024 * 1024,
    const std::map<std::string, std::uint64_t>* verified_originals = nullptr);
}
