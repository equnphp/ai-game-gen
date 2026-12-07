// 整段 WAV 首个开发变体：解码、加工键预像与描述符。只做纯计算，不读取文件、不调用宿主。
#include "engine/audio_wav.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>

namespace gg::runtime {
namespace {
constexpr std::uint64_t chunk_frames = 16384;
constexpr std::string_view variant = "whole-wav-f32le-resident-1";

const unsigned char* bytes_of(std::string_view bytes) {
    return reinterpret_cast<const unsigned char*>(bytes.data());
}
std::uint32_t u16(const unsigned char* p) {
    return std::uint32_t{p[0]} | std::uint32_t{p[1]} << 8;
}
std::uint32_t u32(const unsigned char* p) {
    return std::uint32_t{p[0]} | std::uint32_t{p[1]} << 8 | std::uint32_t{p[2]} << 16 |
        std::uint32_t{p[3]} << 24;
}
std::string_view tag_at(std::string_view bytes, std::size_t at) {
    return bytes.substr(at, 4);
}
void store_u32(unsigned char* p, std::uint32_t value) {
    for (unsigned index = 0; index < 4; ++index) p[index] = static_cast<unsigned char>(value >> (8 * index));
}
bool only_keys(const Json& object, std::initializer_list<const char*> keys) {
    if (!object.is_object() || object.size() != keys.size()) return false;
    for (const auto* key : keys)
        if (!object.contains(key)) return false;
    return true;
}
bool number_in(const Json& value, double low, double high) {
    return value.is_number() && value.get<double>() >= low && value.get<double>() <= high;
}

// binary64 取大端 8 字节的 16 位小写 hex；数值零先规一为正零，再按最近偶数舍入。
std::string f64be(const Json& value) {
    double number = value.get<double>();
    if (number == 0.) number = 0.;
    std::uint64_t bits;
    std::memcpy(&bits, &number, sizeof bits);
    static constexpr char digits[] = "0123456789abcdef";
    std::string out(16, '0');
    for (int index = 15; index >= 0; --index, bits >>= 4) out[static_cast<std::size_t>(index)] = digits[bits & 0xf];
    return out;
}

struct Format {
    std::uint32_t tag = 0, channels = 0, rate = 0, byte_rate = 0, block_align = 0, bits = 0;
};
struct Layout {
    Format format;
    std::size_t data = 0;
    std::uint64_t data_bytes = 0, fact_frames = 0;
    bool fact = false;
};

// 只解析 RIFF 结构与 fmt/fact/data 的位置和算术关系，不转换采样。
Layout inspect(std::string_view bytes) {
    const auto* b = bytes_of(bytes);
    const auto size = bytes.size();
    require(size >= 12, "AUDIO_WAV_INVALID");
    const auto kind = tag_at(bytes, 0);
    // RF64、RIFX 等容器需要其他 profile，不能按普通 PCM 接收。
    require(kind != "RF64" && kind != "RIFX", "AUDIO_PROCESSOR_UNAVAILABLE");
    require(kind == "RIFF" && tag_at(bytes, 8) == "WAVE" && std::uint64_t{u32(b + 4)} + 8 == size,
        "AUDIO_WAV_INVALID");
    Layout layout;
    bool have_format = false, have_data = false;
    std::uint64_t chunks = 0;
    std::uint64_t at = 12;
    for (; at < size;) {
        require(at + 8 <= size, "AUDIO_WAV_INVALID");
        const auto id = tag_at(bytes, static_cast<std::size_t>(at));
        const auto length = std::uint64_t{u32(b + at + 4)};
        const auto body = at + 8;
        const auto padding = length & 1;
        // 奇数长度的数据后必须真有一个填充字节，填充不进入音频。
        require(body + length + padding <= size && ++chunks <= 4096, "AUDIO_WAV_INVALID");
        const auto* p = b + body;
        if (id == "fmt ") {
            require(!have_format && !have_data && (length == 16 || (length == 18 && u16(p + 16) == 0)),
                "AUDIO_WAV_INVALID");
            auto& f = layout.format;
            f.tag = u16(p);
            f.channels = u16(p + 2);
            f.rate = u32(p + 4);
            f.byte_rate = u32(p + 8);
            f.block_align = u16(p + 12);
            f.bits = u16(p + 14);
            have_format = true;
        } else if (id == "data") {
            require(have_format && !have_data, "AUDIO_WAV_INVALID");
            layout.data = body;
            layout.data_bytes = length;
            have_data = true;
        } else if (id == "fact") {
            require(!layout.fact && length == 4, "AUDIO_WAV_INVALID");
            layout.fact = true;
            layout.fact_frames = u32(p);
        } else if (id == "LIST") {
            require(length >= 4 && tag_at(bytes, static_cast<std::size_t>(body)) == "INFO",
                "AUDIO_PROCESSOR_UNAVAILABLE");
        } else {
            // 本首版只跳过名单内的元信息块；其余 FOURCC 需要对应处理器。
            const bool skippable = id == "JUNK" || id == "PAD " || id == "bext" || id == "cue " || id == "smpl";
            require(skippable, "AUDIO_PROCESSOR_UNAVAILABLE");
        }
        at = body + length + padding;
    }
    require(at == size && have_format && have_data, "AUDIO_WAV_INVALID");
    return layout;
}

Json build_preimage(std::string_view cooker_build, std::string_view profile_hash,
    const WavCookSource& source, const Json& settings) {
    Json preimage = Json::object();
    preimage["recipeVersion"] = "gg-audio-pcm-1";
    preimage["cookerBuild"] = cooker_build;
    preimage["sourceVersion"] = source.version_id;
    preimage["sourceHash"] = source.blob_hash;
    preimage["metadataHash"] = source.metadata_hash;
    preimage["dependencyHashes"] = Json::array();
    preimage["profileHash"] = profile_hash;
    preimage["options"] = {{"variant", std::string(variant)}, {"sourceAssetId", source.asset_id},
        {"importSettings", settings}};
    return preimage;
}
}

WavPcm decode_wav(std::string_view bytes, std::uint64_t resident_limit) {
    const auto layout = inspect(bytes);
    const auto& f = layout.format;
    require(f.channels == 1 || f.channels == 2, "AUDIO_PROCESSOR_UNAVAILABLE");
    require(f.rate >= 8000 && f.rate <= 192000, "AUDIO_PROCESSOR_UNAVAILABLE");
    const bool integer = f.tag == 1 && (f.bits == 8 || f.bits == 16 || f.bits == 24 || f.bits == 32);
    const bool floating = f.tag == 3 && f.bits == 32;
    require(integer || floating, "AUDIO_PROCESSOR_UNAVAILABLE");
    require(f.block_align == f.channels * (f.bits / 8) && f.byte_rate == f.rate * f.block_align &&
        layout.data_bytes % f.block_align == 0, "AUDIO_WAV_INVALID");
    const auto frames = layout.data_bytes / f.block_align;
    require(!layout.fact || layout.fact_frames == frames, "AUDIO_WAV_INVALID");
    // 驻留预检先于任何采样转换与输出分配。
    require(frames <= resident_limit / (std::uint64_t{f.channels} * 4), "AUDIO_PCM_RESIDENT_LIMIT");
    WavPcm out;
    out.sample_rate_hz = f.rate;
    out.channels = f.channels;
    out.frames = frames;
    out.pcm.resize(static_cast<std::size_t>(frames) * f.channels * 4);
    const auto* data = bytes_of(bytes) + layout.data;
    const auto width = f.bits / 8;
    const auto count = static_cast<std::size_t>(frames) * f.channels;
    for (std::size_t index = 0; index < count; ++index) {
        const auto* sample = data + index * width;
        std::uint32_t bits = 0;
        if (floating) {
            bits = u32(sample);
            require((bits & 0x7f800000u) != 0x7f800000u, "AUDIO_PCM_NONFINITE_SAMPLE");
        } else {
            double value;
            if (f.bits == 8) {
                value = (static_cast<int>(sample[0]) - 128) / 128.0;
            } else {
                // 最高字节先按有符号数扩展，再拼接其余小端字节。
                std::int64_t raw = static_cast<std::int8_t>(sample[width - 1]);
                for (auto at = width - 1; at-- > 0;) raw = (raw << 8) | sample[at];
                value = static_cast<double>(raw) / std::ldexp(1.0, static_cast<int>(f.bits - 1));
            }
            const auto converted = static_cast<float>(value);
            std::memcpy(&bits, &converted, sizeof bits);
        }
        store_u32(reinterpret_cast<unsigned char*>(out.pcm.data()) + index * 4, bits);
    }
    return out;
}

void check_cooker_build(std::string_view selected, std::string_view actual_executable_bytes) {
    require(content_hash(selected) && hash(actual_executable_bytes) == selected, "COOKER_BUILD_MISMATCH");
}

Json project_import_settings(const Json& settings) {
    require(settings.is_object() && settings.contains("settingsKind") && settings.contains("settingsVersion") &&
        settings.at("settingsKind").is_string() && settings.at("settingsVersion") == 1,
        "AUDIO_IMPORT_UNSUPPORTED");
    const auto kind = text(settings.at("settingsKind"));
    require(only_keys(settings, {"settingsKind", "settingsVersion", "values"}), "AUDIO_IMPORT_UNSUPPORTED");
    const auto& values = settings.at("values");
    Json out = Json::object();
    if (kind == "audio.default") {
        // audio.default/1 原样投影：保留声道与采样率，无归一、无 dither。
        require(values.is_object() && values.empty(), "AUDIO_IMPORT_UNSUPPORTED");
        out["settingsKind"] = "audio.default";
        out["settingsVersion"] = 1;
        out["values"] = Json::object();
        return out;
    }
    // audio.import/1 在本变体只接受「不转换」的设置；任何裁剪、重采样、归一或编码都需另派变体。
    require(kind == "audio.import" && only_keys(values,
        {"channels", "sampleRateHz", "normalize", "codec", "dither", "quality"}), "AUDIO_IMPORT_UNSUPPORTED");
    const auto& normalize = values.at("normalize");
    require(values.at("channels") == "preserve" && values.at("sampleRateHz").is_null() &&
        values.at("codec") == "preserve" && values.at("dither") == false &&
        only_keys(normalize, {"mode", "peakDb", "lufs"}) && normalize.at("mode") == "none" &&
        number_in(normalize.at("peakDb"), -24., 0.) && number_in(normalize.at("lufs"), -36., -5.) &&
        number_in(values.at("quality"), 0., 1.), "AUDIO_IMPORT_UNSUPPORTED");
    out["settingsKind"] = "audio.import";
    out["settingsVersion"] = 1;
    out["values"] = {{"channels", "preserve"}, {"codec", "preserve"}, {"dither", false},
        {"normalize", {{"lufsF64BE", f64be(normalize.at("lufs"))}, {"mode", "none"},
            {"peakDbF64BE", f64be(normalize.at("peakDb"))}}},
        {"qualityF64BE", f64be(values.at("quality"))}, {"sampleRateHz", nullptr}};
    return out;
}

WavCook cook_whole_wav(std::string_view cooker_build, std::string_view profile_hash,
    const WavCookSource& source, std::string_view wav, std::uint64_t resident_limit) {
    // 固定输入先核身份与摘要，随后才读取设置并派生。
    require(content_hash(cooker_build) && content_hash(profile_hash) && content_hash(source.blob_hash) &&
        content_hash(source.metadata_hash) && uuid(source.asset_id) && uuid(source.version_id),
        "COOK_SOURCE_INVALID");
    require(hash(wav) == source.blob_hash, "HASH_MISMATCH");
    require(hash(source.metadata) == source.metadata_hash, "HASH_MISMATCH");
    const auto metadata = parse(source.metadata);
    require(metadata.is_object() && metadata.contains("assetType") && metadata.at("assetType") == "audio" &&
        metadata.contains("importSettings") && metadata.contains("provenance") &&
        metadata.at("provenance").is_object() && metadata.at("provenance").contains("sourceHash") &&
        metadata.at("provenance").at("sourceHash") == source.blob_hash, "AUDIO_IMPORT_UNSUPPORTED");
    WavCook cook;
    cook.import_settings = project_import_settings(metadata.at("importSettings"));
    cook.pcm = decode_wav(wav, resident_limit);
    const auto preimage = build_preimage(cooker_build, profile_hash, source, cook.import_settings);
    cook.preimage = preimage.dump();
    cook.cook_key = hash(cook.preimage);
    const auto bytes_per_frame = std::uint64_t{cook.pcm.channels} * 4;
    Json chunks = Json::array();
    for (std::uint64_t first = 0; first < cook.pcm.frames; first += chunk_frames) {
        const auto frames = std::min(chunk_frames, cook.pcm.frames - first);
        const auto size = static_cast<std::size_t>(frames * bytes_per_frame);
        const auto block = std::string_view(cook.pcm.pcm).substr(static_cast<std::size_t>(first * bytes_per_frame), size);
        chunks.push_back({{"firstFrame", std::to_string(first)}, {"frameCount", frames},
            {"block", {{"bytes", std::to_string(size)}, {"hash", hash(block)}}}});
    }
    Json descriptor = Json::object();
    descriptor["descriptorVersion"] = "gg-audio-pcm-1";
    descriptor["cookKey"] = cook.cook_key;
    descriptor["clipDocumentId"] = nullptr;
    descriptor["sourceAssetId"] = source.asset_id;
    descriptor["sourceAssetVersionId"] = source.version_id;
    descriptor["sourceBlobHash"] = source.blob_hash;
    descriptor["sourceMetadataHash"] = source.metadata_hash;
    descriptor["format"] = "f32le_interleaved";
    descriptor["sampleRateHz"] = cook.pcm.sample_rate_hz;
    descriptor["channels"] = cook.pcm.channels;
    // 首变体只有整段一次播放：intro／loop 为空，整段可循环由 source.loop 决定。
    descriptor["once"] = {{"chunks", chunks}, {"frames", std::to_string(cook.pcm.frames)}};
    descriptor["intro"] = nullptr;
    descriptor["loop"] = nullptr;
    descriptor["loopPolicy"] = {{"regionStartFrame", "0"}, {"regionEndFrame", std::to_string(cook.pcm.frames)},
        {"crossfadeFrames", "0"}, {"fullClipLoop", true}};
    descriptor["stream"] = false;
    descriptor["envelope"] = {{"fadeInFrames", "0"}, {"fadeOutFrames", "0"}};
    cook.descriptor = descriptor;
    cook.buffer_key = hash(descriptor.dump());
    return cook;
}

void verify_whole_cook(const Json& descriptor, const WavCookSource& source,
    std::string_view cooker_build, std::string_view profile_hash,
    const std::function<std::string(const std::string&)>& read) {
    require(descriptor.is_object(), "AUDIO_PCM_FORMAT");
    for (const auto* key : {"descriptorVersion", "format", "stream", "intro", "loop", "sourceAssetId",
             "sourceAssetVersionId", "sourceBlobHash", "sourceMetadataHash", "channels", "once", "cookKey"})
        require(descriptor.contains(key), "AUDIO_PCM_FORMAT");
    require(descriptor.at("descriptorVersion") == "gg-audio-pcm-1" &&
        descriptor.at("format") == "f32le_interleaved" && descriptor.at("stream") == false &&
        descriptor.at("intro").is_null() && descriptor.at("loop").is_null(), "AUDIO_PCM_FORMAT");
    // 描述符里的来源身份必须等于选定的来源，不能只在描述符内部自洽。
    require(text(descriptor.at("sourceAssetId")) == source.asset_id &&
        text(descriptor.at("sourceAssetVersionId")) == source.version_id &&
        text(descriptor.at("sourceBlobHash")) == source.blob_hash &&
        text(descriptor.at("sourceMetadataHash")) == source.metadata_hash, "AUDIO_ASSET_SOURCE_MISMATCH");
    const auto channels = descriptor.at("channels").get<std::uint64_t>();
    const auto& once = descriptor.at("once");
    const auto frames = decimal(once.at("frames"));
    const auto& chunks = once.at("chunks");
    require(chunks.size() == (frames + chunk_frames - 1) / chunk_frames, "AUDIO_PCM_CHUNK_LAYOUT");
    std::uint64_t offset = 0;
    for (const auto& chunk : chunks) {
        const auto count = chunk.at("frameCount").get<std::uint64_t>();
        require(offset < frames && decimal(chunk.at("firstFrame")) == offset &&
            count == std::min(chunk_frames, frames - offset), "AUDIO_PCM_CHUNK_LAYOUT");
        const auto& block = chunk.at("block");
        const auto size = count * channels * 4;
        require(decimal(block.at("bytes")) == size, "AUDIO_PCM_BLOCK_MISMATCH");
        const auto key = text(block.at("hash"));
        const auto bytes = read(key);
        require(bytes.size() == size && hash(bytes) == key, "HASH_MISMATCH");
        for (std::size_t index = 3; index < bytes.size(); index += 4)
            require((static_cast<unsigned char>(bytes[index]) & 0x7f) != 0x7f ||
                (static_cast<unsigned char>(bytes[index - 1]) & 0x80) == 0, "AUDIO_PCM_NONFINITE_SAMPLE");
        offset += count;
    }
    require(offset == frames, "AUDIO_PCM_CHUNK_LAYOUT");
    // 预像由权威输入重建，描述符里的 cookKey 必须等于它的摘要。
    const auto settings = project_import_settings(parse(source.metadata).at("importSettings"));
    const auto rebuilt = build_preimage(cooker_build, profile_hash, source, settings);
    require(hash(rebuilt.dump()) == text(descriptor.at("cookKey")), "COOK_KEY_MISMATCH");
}
}