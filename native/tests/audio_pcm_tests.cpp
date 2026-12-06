// 针对绑定单元使用可控的 Artifact 读入口，保留实际二进制摘要和分块边界。
#include "engine/audio_pcm.hpp"

#include <algorithm>
#include <iostream>

namespace {
using namespace gg;
using namespace gg::runtime;
constexpr auto asset = "00000000-0000-4000-8000-000000000001";
constexpr auto version = "00000000-0000-4000-8000-000000000002";
constexpr auto clip = "00000000-0000-4000-8000-000000000003";

struct Fixture {
    Json bundle;
    std::map<std::string, std::string> data;
    unsigned calls = 0;

    Json block(std::string bytes, const char* purpose, const char* mime) {
        const auto key = hash(bytes);
        Json ref{{"hash", key}, {"bytes", std::to_string(bytes.size())}};
        auto row = ref;
        row["purpose"] = purpose;
        row["mediaType"] = mime;
        bundle["blocks"].push_back(std::move(row));
        data.emplace(key, std::move(bytes));
        return ref;
    }

    explicit Fixture(bool nonfinite = false, bool empty = false) {
        bundle = {{"bundleFormat", "gg-runtime-bundle-1.2"}, {"blocks", Json::array()},
            {"audio", {{"profileId", "gg-audio-io-1"}, {"buffers", Json::array()}, {"sources", Json::array()}}}};
        const auto original = block(std::string(
            "RIFF\x2c\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x03\x00\x01\x00"
            "\x80\xbb\x00\x00\x00\xee\x02\x00\x04\x00\x20\x00"
            "data\x08\x00\x00\x00\x00\x00\x00\x3f\x00\x00\x00\xbf", 52), "asset", "audio/wav");
        const auto metadata = hash("fixed source metadata");
        bundle["assets"] = Json::array({{{"assetId", asset}, {"assetVersionId", version},
            {"sourceBlobHash", original.at("hash")}, {"sourceMetadataHash", metadata},
            {"blockHash", original.at("hash")}, {"mediaType", "audio/wav"}, {"bytes", original.at("bytes")}}});
        auto chunks = Json::array();
        if (!empty) {
            std::string samples{"\x00\x00\x00\x3f\x00\x00\x00\xbf", 8};
            if (nonfinite) samples.replace(4, 4, "\x00\x00\x80\x7f", 4);
            chunks.push_back({{"firstFrame", "0"}, {"frameCount", 2},
                {"block", block(std::move(samples), "audio_pcm", "application/octet-stream")}});
        }
        const char* frames = empty ? "0" : "2";
        Json descriptor{{"descriptorVersion", "gg-audio-pcm-1"}, {"cookKey", hash("fixed cook key")},
            {"clipDocumentId", clip}, {"sourceAssetId", asset}, {"sourceAssetVersionId", version},
            {"sourceBlobHash", original.at("hash")}, {"sourceMetadataHash", metadata},
            {"format", "f32le_interleaved"}, {"sampleRateHz", 48000}, {"channels", 1},
            {"once", {{"frames", frames}, {"chunks", chunks}}}, {"intro", nullptr}, {"loop", nullptr},
            {"loopPolicy", {{"regionStartFrame", "0"}, {"regionEndFrame", frames},
                {"crossfadeFrames", "0"}, {"fullClipLoop", true}}}, {"stream", false},
            {"envelope", {{"fadeInFrames", "0"}, {"fadeOutFrames", "0"}}}};
        const auto key = hash(descriptor.dump());
        bundle["audio"]["buffers"].push_back({{"bufferKey", key}, {"descriptor", descriptor}});
        bundle["audio"]["sources"].push_back({{"bufferKey", key}, {"nativeTransport", nullptr}, {"loop", true}});
    }

    Json& descriptor() { return bundle["audio"]["buffers"][0]["descriptor"]; }

    void refresh_key() {
        const auto key = hash(descriptor().dump());
        bundle["audio"]["buffers"][0]["bufferKey"] = key;
        bundle["audio"]["sources"][0]["bufferKey"] = key;
    }

    AudioPcmResources bind(std::uint64_t limit = 8) {
        return bind_audio_pcm(bundle, [this](const auto& key, auto offset, auto max_bytes) {
            ++calls;
            // 让读取刻意在 f32 样本中间分段，绑定器须按完整字节验证而非按传输边界解样本。
            return data.at(key).substr(static_cast<std::size_t>(offset), std::min<std::size_t>(3, max_bytes));
        }, limit);
    }
};

template<class Run>
void rejects(const char* expected, Run run) {
    try { run(); }
    catch (const Error& error) {
        require(error.code == expected, "UNEXPECTED_AUDIO_TEST_ERROR");
        return;
    }
    throw Error("AUDIO_TEST_DID_NOT_REJECT");
}

void nominal() {
    Fixture fixture;
    const auto resources = fixture.bind();
    require(resources.descriptors.size() == 1 && resources.pcm_blocks.size() == 1 &&
        resources.pcm_blocks.begin()->second == std::string("\x00\x00\x00\x3f\x00\x00\x00\xbf", 8) &&
        resources.resident_bytes == 8 && fixture.calls >= 4, "AUDIO_TEST_BIND");
    Fixture empty(false, true);
    const auto silence = empty.bind(0);
    require(silence.descriptors.size() == 1 && silence.pcm_blocks.empty() &&
        silence.resident_bytes == 0, "AUDIO_TEST_EMPTY");
    Fixture loop;
    loop.descriptor()["intro"] = loop.descriptor()["once"];
    loop.descriptor()["loop"] = loop.descriptor()["once"];
    loop.descriptor()["loopPolicy"]["fullClipLoop"] = false;
    loop.refresh_key();
    const auto repeating = loop.bind(24);
    require(repeating.pcm_blocks.size() == 1 && repeating.resident_bytes == 24,
        "AUDIO_TEST_LOOP_BUDGET");
    const auto calls = loop.calls;
    rejects("AUDIO_PCM_RESIDENT_LIMIT", [&] { (void)loop.bind(23); });
    require(loop.calls == calls, "AUDIO_TEST_READ_BEFORE_RESERVATION");
}

void preflight() {
    Fixture fixture;
    rejects("AUDIO_PCM_RESIDENT_LIMIT", [&] { (void)fixture.bind(7); });
    fixture.descriptor()["stream"] = true;
    fixture.refresh_key();
    rejects("AUDIO_STREAM_UNSUPPORTED", [&] { (void)fixture.bind(); });
    fixture.descriptor()["stream"] = false;
    fixture.descriptor()["once"]["chunks"][0]["firstFrame"] = "1";
    fixture.refresh_key();
    rejects("AUDIO_PCM_CHUNK_LAYOUT", [&] { (void)fixture.bind(); });
    require(fixture.calls == 0, "AUDIO_TEST_READ_BEFORE_RESERVATION");
}

void corrupt() {
    Fixture fixture;
    auto committed = fixture.bind();
    const auto hash = committed.pcm_blocks.begin()->first;
    fixture.data[hash][0] ^= 1;
    rejects("HASH_MISMATCH", [&] { committed = fixture.bind(); });
    require(committed.pcm_blocks.at(hash)[0] == 0 && committed.resident_bytes == 8, "AUDIO_TEST_ATOMIC");
    fixture.data[hash] = committed.pcm_blocks.at(hash) + '!';
    rejects("AUDIO_RESOURCE_LENGTH_MISMATCH", [&] { (void)fixture.bind(); });
    Fixture nonfinite(true);
    rejects("AUDIO_PCM_NONFINITE_SAMPLE", [&] { (void)nonfinite.bind(); });
    Fixture missing;
    missing.data[missing.bundle["blocks"][0]["hash"].get<std::string>()].clear();
    rejects("AUDIO_RESOURCE_LENGTH_MISMATCH", [&] { (void)missing.bind(); });
}
}

int main() {
    try {
        nominal();
        preflight();
        corrupt();
        std::cout << "audio-pcm basic cases passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
