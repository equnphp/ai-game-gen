// 整段 WAV 首变体的基础自测：对照 engine-wav-h1-memory.1 的冻结向量。
// golden 与 8 个正向向量逐字节比较预像、PCM、描述符与 bufferKey；反向向量覆盖解码、固定输入、
// 导入准入、构建身份与读回。N19、N20 属于快照加载阶段，由开发驱动覆盖，不在此处。
#include "engine/audio_wav.hpp"

#include <filesystem>
#include <fstream>
#include <functional>
#include <iostream>
#include <iterator>
#include <map>
#include <memory>

using namespace gg;
using namespace gg::runtime;
namespace fs = std::filesystem;

namespace {
void expect(bool condition, const char* what) {
    if (!condition) throw Error(what);
}
std::string read_file(const fs::path& path) {
    std::ifstream file(path, std::ios::binary);
    expect(bool(file), "VECTOR_OPEN");
    return {std::istreambuf_iterator<char>(file), {}};
}
Json load(const char* name) {
    return parse(read_file(fs::path{GG_WAV_VECTORS} / name));
}
std::string unhex(const std::string& hex) {
    expect(hex.size() % 2 == 0, "VECTOR_HEX");
    const auto digit = [](char c) { return c <= '9' ? c - '0' : c - 'a' + 10; };
    std::string out;
    for (std::size_t index = 0; index < hex.size(); index += 2)
        out.push_back(static_cast<char>(digit(hex[index]) * 16 + digit(hex[index + 1])));
    return out;
}
std::string le32(std::uint32_t value) {
    std::string out(4, '\0');
    for (unsigned index = 0; index < 4; ++index) out[index] = static_cast<char>(value >> (8 * index));
    return out;
}
std::string zeros(const Json& vector, const char* key) {
    return vector.contains(key) ? std::string(vector.at(key).get<std::size_t>(), '\0') : std::string();
}
std::string wav_of(const Json& vector) {
    if (vector.contains("wavHex")) return unhex(vector.at("wavHex").get<std::string>());
    return unhex(vector.at("wavPrefixHex").get<std::string>()) + zeros(vector, "wavSuffixZeroBytes");
}
std::string pcm_of(const Json& vector) {
    return (vector.contains("pcmHex") ? unhex(vector.at("pcmHex").get<std::string>()) : std::string()) +
        zeros(vector, "pcmZeroBytes");
}
const Json& vector_named(const Json& table, const char* id) {
    for (const auto& vector : table.at("vectors"))
        if (vector.at("id") == id) return vector;
    throw Error("VECTOR_MISSING");
}
WavCookSource source_of(const Json& vector) {
    const auto preimage = parse(vector.at("preimageCanonicalUtf8").get<std::string>());
    return {text(preimage.at("options").at("sourceAssetId")), text(preimage.at("sourceVersion")),
        text(preimage.at("sourceHash")), text(preimage.at("metadataHash")),
        vector.at("metadataCanonicalUtf8").get<std::string>()};
}
// 从已加工的 PCM 按描述符切块并索引，模拟受信 Artifact 的读回入口。
using Blocks = std::map<std::string, std::string>;
std::shared_ptr<Blocks> blocks_of(const WavCook& cook) {
    auto blocks = std::make_shared<Blocks>();
    for (const auto& chunk : cook.descriptor.at("once").at("chunks")) {
        const auto first = decimal(chunk.at("firstFrame")) * cook.pcm.channels * 4;
        const auto size = decimal(chunk.at("block").at("bytes"));
        (*blocks)[text(chunk.at("block").at("hash"))] =
            cook.pcm.pcm.substr(static_cast<std::size_t>(first), static_cast<std::size_t>(size));
    }
    return blocks;
}
std::function<std::string(const std::string&)> reader(const std::shared_ptr<Blocks>& blocks) {
    return [blocks](const std::string& key) { return blocks->at(key); };
}
std::string expect_error(const std::function<void()>& run) {
    try {
        run();
    } catch (const Error& error) {
        return error.code;
    }
    return "none";
}

void check_cook(const WavCook& cook, const Json& vector, const WavCookSource& source,
    const std::string& build, const std::string& profile) {
    expect(cook.preimage == vector.at("preimageCanonicalUtf8").get<std::string>(), "PREIMAGE_BYTES");
    expect(cook.cook_key == text(vector.at("cookKey")), "COOK_KEY");
    expect(cook.pcm.pcm == pcm_of(vector), "PCM_BYTES");
    expect(hash(cook.pcm.pcm) == text(vector.at("pcmHash")), "PCM_HASH");
    expect(cook.descriptor == vector.at("descriptor"), "DESCRIPTOR");
    expect(cook.buffer_key == text(vector.at("bufferKey")), "BUFFER_KEY");
    expect(vector.at("wavBytes").get<std::size_t>() == wav_of(vector).size(), "WAV_BYTES");
    verify_whole_cook(cook.descriptor, source, build, profile, reader(blocks_of(cook)));
}

void golden() {
    const auto binding = load("positive.json").at("syntheticBinding");
    const auto build = text(binding.at("cookerBuild")), profile = text(binding.at("profileHash"));
    const auto wav = read_file(fs::path{GG_WAV_VECTORS} / "golden.wav");
    const auto metadata = read_file(fs::path{GG_WAV_VECTORS} / "golden.metadata.json");
    const auto preimage = read_file(fs::path{GG_WAV_VECTORS} / "golden.preimage.json");
    const auto fields = parse(preimage);
    const WavCookSource source{text(fields.at("options").at("sourceAssetId")),
        text(fields.at("sourceVersion")), text(fields.at("sourceHash")), text(fields.at("metadataHash")),
        metadata};
    expect(hash(metadata) == source.metadata_hash, "GOLDEN_METADATA_HASH");
    const auto cook = cook_whole_wav(build, profile, source, wav);
    expect(cook.preimage == preimage, "GOLDEN_PREIMAGE");
    expect(cook.cook_key == hash(preimage), "GOLDEN_COOK_KEY");
    expect(cook.pcm.pcm == read_file(fs::path{GG_WAV_VECTORS} / "golden.pcm"), "GOLDEN_PCM");
    const auto expected = parse(read_file(fs::path{GG_WAV_VECTORS} / "golden.descriptor.json"));
    expect(cook.descriptor == expected, "GOLDEN_DESCRIPTOR");
    expect(cook.buffer_key == hash(expected.dump()), "GOLDEN_BUFFER_KEY");
    verify_whole_cook(cook.descriptor, source, build, profile, reader(blocks_of(cook)));
}

void positive() {
    const auto table = load("positive.json");
    const auto binding = table.at("syntheticBinding");
    const auto build = text(binding.at("cookerBuild")), profile = text(binding.at("profileHash"));
    expect(table.at("vectors").size() == 8, "POSITIVE_COUNT");
    for (const auto& vector : table.at("vectors")) {
        const auto source = source_of(vector);
        check_cook(cook_whole_wav(build, profile, source, wav_of(vector)), vector, source, build, profile);
    }
}

void decode() {
    const auto table = load("negative.json");
    for (const auto* id : {"N01-riff-length", "N02-byte-rate", "N03-block-align", "N04-partial-frame",
             "N05-duplicate-data", "N06-nan", "N07-unsupported-codec", "N08-f32-infinity",
             "N09-missing-pad"}) {
        const auto& vector = vector_named(table, id);
        const auto code = expect_error([&] { (void)decode_wav(unhex(vector.at("wavHex").get<std::string>())); });
        expect(code == text(vector.at("expectedDiagnostic")), id);
    }
    // N18：合法的 PCM8 单声道 8000 Hz、16777217 个静音采样；解码后驻留 67108868 字节，超过 64 MiB。
    const std::string samples(16777217, static_cast<char>(0x80));
    const std::string body = std::string("WAVE") + "fmt " + le32(16) + le32(0x00010001) + le32(8000) +
        le32(8000) + std::string("\x01\x00\x08\x00", 4) + "data" + le32(16777217) + samples + std::string(1, '\0');
    const std::string wav = std::string("RIFF") + le32(static_cast<std::uint32_t>(body.size())) + body;
    const auto& vector = vector_named(table, "N18-resident-budget");
    expect(expect_error([&] { (void)decode_wav(wav); }) == text(vector.at("expectedDiagnostic")), "N18");
    expect(decode_wav(wav, 128ULL * 1024 * 1024).frames == 16777217, "N18_EXPANDED_LIMIT");
}

void readback() {
    const auto table = load("negative.json");
    const auto positives = load("positive.json");
    const auto binding = positives.at("syntheticBinding");
    const auto build = text(binding.at("cookerBuild")), profile = text(binding.at("profileHash"));
    const auto& p01 = vector_named(positives, "P01-s16-stereo");
    const auto& p08 = vector_named(positives, "P08-same-pcm-import");
    const auto expected = [&](const char* id) { return text(vector_named(table, id).at("expectedDiagnostic")); };
    // N10：元数据追加一个空格，但沿用原 metadataHash。
    auto source = source_of(p01);
    source.metadata += " ";
    expect(expect_error([&] { (void)cook_whole_wav(build, profile, source, wav_of(p01)); }) ==
        expected("N10-metadata"), "N10");
    // N11：来源末字节被改，但沿用原 sourceHash。
    source = source_of(p01);
    auto wav = wav_of(p01);
    wav.back() = static_cast<char>(0x3f);
    expect(expect_error([&] { (void)cook_whole_wav(build, profile, source, wav); }) == expected("N11-source"),
        "N11");
    // N12：audio.import 的 normalize.mode 改为 peak，并重绑完整元数据摘要。
    source = source_of(p08);
    auto metadata = parse(source.metadata);
    metadata["importSettings"]["values"]["normalize"]["mode"] = "peak";
    source.metadata = metadata.dump();
    source.metadata_hash = hash(source.metadata);
    expect(expect_error([&] { (void)cook_whole_wav(build, profile, source, wav_of(p08)); }) ==
        expected("N12-import"), "N12");
    // N13：实际执行的处理器摘要与选定的 cookerBuild 不同。
    expect(expect_error([&] { check_cooker_build(build, "another-executable"); }) == expected("N13-executable"),
        "N13");
    source = source_of(p01);
    const auto cook = cook_whole_wav(build, profile, source, wav_of(p01));
    // N14：只在描述符里把来源版本改成 003，bufferKey 仍自洽。
    auto descriptor = cook.descriptor;
    descriptor["sourceAssetVersionId"] = "81100000-0000-4000-8000-000000000003";
    expect(expect_error([&] { verify_whole_cook(descriptor, source, build, profile, reader(blocks_of(cook))); }) ==
        expected("N14-key"), "N14");
    // N15：读回的第一个 PCM 字节被翻转，块摘要保持不变。
    auto corrupted = blocks_of(cook);
    (*corrupted)[text(cook.descriptor.at("once").at("chunks").at(0).at("block").at("hash"))][0] =
        static_cast<char>(0x01);
    expect(expect_error([&] { verify_whole_cook(cook.descriptor, source, build, profile, reader(corrupted)); }) ==
        expected("N15-corrupt-pcm"), "N15");
    // N16：P07 的两块互换后重算 bufferKey，次序不再连续。
    const auto& p07 = vector_named(positives, "P07-boundary");
    const auto boundary = cook_whole_wav(build, profile, source_of(p07), wav_of(p07));
    descriptor = boundary.descriptor;
    std::swap(descriptor["once"]["chunks"][0], descriptor["once"]["chunks"][1]);
    expect(expect_error([&] {
        verify_whole_cook(descriptor, source_of(p07), build, profile, reader(blocks_of(boundary)));
    }) == expected("N16-chunk-boundary"), "N16");
    // N17：预像末尾多一个换行时算出的 cookKey，即使写回描述符，也与权威输入重建的结果不符。
    descriptor = cook.descriptor;
    descriptor["cookKey"] = hash(cook.preimage + "\n");
    expect(expect_error([&] { verify_whole_cook(descriptor, source, build, profile, reader(blocks_of(cook))); }) ==
        expected("N17-preimage"), "N17");
}
}

int main(int argc, char** argv) {
    try {
        require(argc == 2, "usage: gg-audio-wav-tests <golden|positive|decode|readback>");
        const std::string_view choice = argv[1];
        if (choice == "golden") golden();
        else if (choice == "positive") positive();
        else if (choice == "decode") decode();
        else if (choice == "readback") readback();
        else throw Error("VECTOR_CASE");
        std::cout << "audio-wav " << argv[1] << " passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}