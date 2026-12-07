// 只绑定 canonical PCM，解码原文件、播放器与 Host 租约均由各自的入口负责。
#include "engine/audio_pcm.hpp"
#include "engine/resource.hpp"

#include <algorithm>
#include <set>

namespace gg::runtime {
namespace {
constexpr std::uint64_t mib = 1024 * 1024;
constexpr std::uint64_t max_resident = 64 * mib;
constexpr std::uint64_t chunk_frames = 16384;
using BlockSizes = std::map<std::string, std::uint64_t>;
using Index = std::map<std::string, const Json*>;

const Json& lookup(const Index& index, const Json& key, const char* error) {
    const auto found = index.find(text(key));
    require(found != index.end(), error);
    return *found->second;
}

void bind_asset(const Json& descriptor, const Index& assets, const Index& blocks, BlockSizes& originals) {
    const auto& asset = lookup(assets, descriptor.at("sourceAssetId"), "AUDIO_ASSET_MISSING");
    require(asset.at("assetVersionId") == descriptor.at("sourceAssetVersionId") &&
        asset.at("sourceBlobHash") == descriptor.at("sourceBlobHash") &&
        asset.at("sourceMetadataHash") == descriptor.at("sourceMetadataHash") &&
        asset.at("blockHash") == asset.at("sourceBlobHash"), "AUDIO_ASSET_SOURCE_MISMATCH");
    const auto& block = lookup(blocks, asset.at("blockHash"), "AUDIO_ASSET_BLOCK_MISSING");
    const auto bytes = runtime_u64(asset.at("bytes"));
    require(bytes > 0 && bytes <= 64 * mib && text(asset.at("mediaType")).starts_with("audio/") &&
        block.at("mediaType") == asset.at("mediaType") && block.at("purpose") == "asset" &&
        block.at("bytes") == asset.at("bytes"), "AUDIO_ASSET_BLOCK_MISMATCH");
    originals.emplace(text(asset.at("blockHash")), bytes);
}

void bind_part(const Json& part, std::uint64_t channels, const Index& blocks, BlockSizes& pcm) {
    const auto frames = runtime_u64(part.at("frames"));
    const auto& chunks = part.at("chunks");
    std::uint64_t offset = 0;
    for (const auto& chunk : chunks) {
        const auto count = chunk.at("frameCount").get<std::uint64_t>();
        require(offset < frames && runtime_u64(chunk.at("firstFrame")) == offset &&
            count == std::min(chunk_frames, frames - offset), "AUDIO_PCM_CHUNK_LAYOUT");
        const auto bytes = count * channels * 4;
        const auto& reference = chunk.at("block");
        const auto& row = lookup(blocks, reference.at("hash"), "AUDIO_PCM_BLOCK_MISSING");
        require(row.at("purpose") == "audio_pcm" && row.at("bytes") == reference.at("bytes") &&
            runtime_u64(reference.at("bytes")) == bytes, "AUDIO_PCM_BLOCK_MISMATCH");
        pcm.emplace(text(reference.at("hash")), bytes);
        offset += count;
    }
    require(offset == frames, "AUDIO_PCM_CHUNK_LAYOUT");
}

void bind_parts(const Json& descriptor, const Index& blocks, BlockSizes& pcm,
    std::uint64_t limit, std::uint64_t& resident) {
    const auto channels = descriptor.at("channels").get<std::uint64_t>();
    const auto rate = descriptor.at("sampleRateHz").get<std::uint64_t>();
    require((channels == 1 || channels == 2) && rate >= 8000 && rate <= 192000, "AUDIO_PCM_FORMAT");
    require(descriptor.at("stream") == false, "AUDIO_STREAM_UNSUPPORTED");
    const auto& intro = descriptor.at("intro");
    const auto& loop = descriptor.at("loop");
    const auto& policy = descriptor.at("loopPolicy");
    const auto& once = descriptor.at("once");
    const auto frames = runtime_u64(once.at("frames"));
    const auto start = runtime_u64(policy.at("regionStartFrame"));
    const auto end = runtime_u64(policy.at("regionEndFrame"));
    const auto fade = runtime_u64(policy.at("crossfadeFrames"));
    require(start <= end && end <= frames && fade <= (end - start) / 2, "AUDIO_PCM_LOOP_LAYOUT");
    if (policy.at("fullClipLoop") == true) {
        require(start == 0 && end == frames && fade == 0 && intro.is_null() && loop.is_null(),
            "AUDIO_PCM_LOOP_LAYOUT");
    } else if (!intro.is_null() || !loop.is_null()) {
        require(!intro.is_null() && !loop.is_null() && end > start &&
            runtime_u64(intro.at("frames")) == end && runtime_u64(loop.at("frames")) == end - start - fade,
            "AUDIO_PCM_LOOP_LAYOUT");
    } else {
        require(start == 0 && end == 0, "AUDIO_PCM_LOOP_LAYOUT");
    }
    const auto& envelope = descriptor.at("envelope");
    (void)runtime_u64(envelope.at("fadeInFrames"));
    (void)runtime_u64(envelope.at("fadeOutFrames"));

    for (const auto* part : {&once, &intro, &loop}) {
        if (part->is_null()) continue;
        // 以每个播放 part 的逻辑长度计量。内容寻址去重不等于 Host 驻留分配去重。
        const auto part_frames = runtime_u64(part->at("frames"));
        const auto bytes_per_frame = channels * 4;
        require(part_frames <= (limit - resident) / bytes_per_frame, "AUDIO_PCM_RESIDENT_LIMIT");
        resident += part_frames * bytes_per_frame;
        bind_part(*part, channels, blocks, pcm);
    }
}

std::string read_verified(const AudioArtifactRead& read, const std::string& key,
    std::uint64_t size, bool preserve_pcm) {
    Hasher digest;
    std::string output;
    if (preserve_pcm) output.reserve(static_cast<std::size_t>(size));
    for (std::uint64_t offset = 0; offset < size;) {
        const auto max_bytes = static_cast<std::size_t>(std::min(mib, size - offset));
        const auto part = read(key, offset, max_bytes);
        require(!part.empty() && part.size() <= max_bytes, "AUDIO_RESOURCE_LENGTH_MISMATCH");
        digest.update(part);
        if (preserve_pcm) output += part;
        offset += part.size();
    }
    require(read(key, size, 1).empty(), "AUDIO_RESOURCE_LENGTH_MISMATCH");
    require(digest.finish() == key, "HASH_MISMATCH");
    if (preserve_pcm) {
        // 分块传输可以切在样本中间。摘要完整后按 IEEE 754 little-endian 指数位校验。
        for (std::size_t i = 0; i < output.size(); i += 4) {
            const auto high = static_cast<unsigned char>(output[i + 3]);
            const auto low = static_cast<unsigned char>(output[i + 2]);
            require((high & 0x7f) != 0x7f || (low & 0x80) == 0, "AUDIO_PCM_NONFINITE_SAMPLE");
        }
    }
    return output;
}
}

AudioPcmResources bind_audio_pcm(const Json& bundle, const AudioArtifactRead& read,
    std::uint64_t resident_limit, const std::map<std::string, std::uint64_t>* verified_originals) {
    require(bundle.at("bundleFormat") == "gg-runtime-bundle-1.2", "BUNDLE_FORMAT_UNSUPPORTED");
    const auto& audio = bundle.at("audio");
    require(audio.at("profileId") == "gg-audio-io-1" && bool(read), "AUDIO_PCM_PROFILE_UNSUPPORTED");
    const auto limit = std::min(max_resident, resident_limit);
    AudioPcmResources candidate;
    Index blocks, assets;
    for (const auto& row : bundle.at("blocks")) {
        const auto key = text(row.at("hash"));
        require(content_hash(key) && blocks.emplace(key, &row).second, "BUNDLE_DUPLICATE_BLOCK");
    }
    for (const auto& row : bundle.at("assets"))
        require(assets.emplace(text(row.at("assetId")), &row).second, "BUNDLE_DUPLICATE_ASSET");

    BlockSizes originals, pcm;
    std::map<std::string, std::string> cooking;
    for (const auto& row : audio.at("buffers")) {
        const auto key = text(row.at("bufferKey"));
        const auto& descriptor = row.at("descriptor");
        require(descriptor.at("descriptorVersion") == "gg-audio-pcm-1" &&
            descriptor.at("format") == "f32le_interleaved", "AUDIO_PCM_FORMAT");
        require(key == hash(descriptor.dump()), "AUDIO_PCM_KEY_MISMATCH");
        const auto cook_key = text(descriptor.at("cookKey"));
        require(content_hash(cook_key), "AUDIO_PCM_KEY_MISMATCH");
        const auto [existing, first] = cooking.emplace(cook_key, key);
        require(first || existing->second == key, "COOK_NONDETERMINISTIC");
        require(candidate.descriptors.emplace(key, descriptor).second, "AUDIO_PCM_DUPLICATE_BUFFER");
        bind_asset(descriptor, assets, blocks, originals);
        bind_parts(descriptor, blocks, pcm, limit, candidate.resident_bytes);
    }
    for (const auto& [key, row] : blocks) {
        if (row->at("purpose") == "audio_pcm") require(pcm.contains(key), "AUDIO_PCM_BLOCK_UNBOUND");
        require(row->at("purpose") != "audio_native", "AUDIO_NATIVE_TRANSPORT_UNSUPPORTED");
    }
    std::set<std::string> used;
    for (const auto& source : audio.at("sources")) {
        const auto key = text(source.at("bufferKey"));
        const auto bound = candidate.descriptors.find(key);
        require(bound != candidate.descriptors.end(), "AUDIO_PCM_BUFFER_MISSING");
        require(source.at("nativeTransport").is_null(), "AUDIO_NATIVE_TRANSPORT_UNSUPPORTED");
        if (source.at("loop") == true) {
            const auto& descriptor = bound->second;
            require(descriptor.at("loopPolicy").at("fullClipLoop") == true || !descriptor.at("loop").is_null(),
                "AUDIO_PCM_LOOP_LAYOUT");
        }
        used.insert(key);
    }
    require(used.size() == candidate.descriptors.size(), "AUDIO_PCM_BUFFER_UNBOUND");

    // 任何错误只销毁候选，已经发布的上一代资源集由调用方继续持有。
    for (const auto& [key, bytes] : originals) {
        if (verified_originals) {
            const auto known = verified_originals->find(key);
            require(known != verified_originals->end() && known->second == bytes, "AUDIO_RESOURCE_LENGTH_MISMATCH");
            continue;
        }
        (void)read_verified(read, key, bytes, false);
    }
    for (const auto& [key, bytes] : pcm) candidate.pcm_blocks.emplace(key, read_verified(read, key, bytes, true));
    return candidate;
}
}
