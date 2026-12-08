// 用固定组装夹具验证 C 接口；只访问测试进程内的数据与输出。
#include "package_c.h"
#include "package.hpp"

#include <nlohmann/json.hpp>
#include <algorithm>
#include <array>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <map>
#include <stdexcept>
#include <string>
#include <vector>

namespace {
using Bytes = std::vector<std::uint8_t>;
using Json = nlohmann::json;
namespace fs = std::filesystem;

void need(bool ok, const char* message) {
    if (!ok) throw std::runtime_error(message);
}

Bytes read_file(const fs::path& path) {
    need(fs::is_regular_file(fs::symlink_status(path)), "TEST_FILE");
    const auto size = fs::file_size(path);
    need(size <= GG_ANDROID_PLAYER_MAX_BYTES, "TEST_FILE_SIZE");
    std::ifstream input(path, std::ios::binary);
    need(input.good(), "TEST_FILE_READ");
    Bytes bytes(static_cast<std::size_t>(size));
    if (!bytes.empty()) input.read(reinterpret_cast<char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
    need(input.good() && input.peek() == std::char_traits<char>::eof(), "TEST_FILE_READ");
    return bytes;
}

std::array<std::uint8_t, 32> raw_hash(const Bytes& bytes) {
    const auto text = gg::android_player::sha256(bytes);
    need(text.size() == 71 && text.substr(0, 7) == "sha256:", "TEST_HASH");
    std::array<std::uint8_t, 32> result{};
    auto digit = [](char c) -> unsigned {
        if (c >= '0' && c <= '9') return static_cast<unsigned>(c - '0');
        if (c >= 'a' && c <= 'f') return static_cast<unsigned>(c - 'a' + 10);
        throw std::runtime_error("TEST_HASH");
    };
    for (std::size_t i = 0; i < result.size(); ++i)
        result[i] = static_cast<std::uint8_t>((digit(text[7 + i * 2]) << 4) | digit(text[8 + i * 2]));
    return result;
}

struct Context {
    const std::map<std::string, Bytes>* files{};
    Bytes output;
    std::string missing;
    std::string corrupt;
    bool fail_read{};
    bool zero_read{};
    bool fail_write{};
    bool invalid_write_count{};
    bool cancel_now{};
    bool cancel_after_write{};
    std::size_t cancel_after_bytes{};
    std::size_t reads{};
    std::size_t writes{};
    std::size_t expected_reads{};
    std::size_t polls_after_reads{};
    std::size_t cancel_after_read_polls{};
    std::size_t callbacks_after_stop{};
    bool stopped{};
};

// 模拟受信宿主按逻辑名从固定数据闭包读取，允许分块短读。
int32_t read_cb(void* opaque, const char* name, size_t name_bytes, uint64_t offset,
                uint8_t* buffer, size_t capacity, size_t* read_bytes, uint64_t* file_size) {
    auto& ctx = *static_cast<Context*>(opaque);
    if (ctx.stopped) ++ctx.callbacks_after_stop;
    ++ctx.reads;
    *read_bytes = 0;
    *file_size = 0;
    const std::string key(name, name_bytes);
    if (ctx.fail_read) { ctx.stopped = true; return GG_APK_READ_ERROR; }
    if (key == ctx.missing) { ctx.stopped = true; return GG_APK_READ_NOT_FOUND; }
    const auto it = ctx.files->find(key);
    if (it == ctx.files->end()) return GG_APK_READ_NOT_FOUND;
    const auto& source = it->second;
    *file_size = source.size();
    if (offset > source.size()) return GG_APK_READ_ERROR;
    const auto count = std::min({capacity, source.size() - static_cast<std::size_t>(offset), std::size_t{4096}});
    if (!ctx.zero_read && count != 0) {
        std::memcpy(buffer, source.data() + static_cast<std::size_t>(offset), count);
        if (key == ctx.corrupt && offset == 0) buffer[0] ^= 1;
        *read_bytes = count;
    }
    return GG_APK_READ_OK;
}

// 失败时仍如实返回已写字节，用于验证半包清理回执。
int32_t write_cb(void* opaque, const uint8_t* bytes, size_t length, size_t* accepted) {
    auto& ctx = *static_cast<Context*>(opaque);
    if (ctx.stopped) ++ctx.callbacks_after_stop;
    ++ctx.writes;
    if (ctx.invalid_write_count) {
        *accepted = length + 1;
        ctx.stopped = true;
        return 0;
    }
    const auto count = ctx.fail_write ? std::min(length, std::size_t{7}) : length;
    ctx.output.insert(ctx.output.end(), bytes, bytes + count);
    *accepted = count;
    if (ctx.fail_write) ctx.stopped = true;
    return ctx.fail_write ? 1 : 0;
}

int32_t cancel_cb(void* opaque) {
    auto& ctx = *static_cast<Context*>(opaque);
    if (ctx.stopped) ++ctx.callbacks_after_stop;
    if (ctx.expected_reads && ctx.reads >= ctx.expected_reads) ++ctx.polls_after_reads;
    const bool cancelled = ctx.cancel_now || (ctx.cancel_after_write && !ctx.output.empty()) ||
        (ctx.cancel_after_bytes && ctx.output.size() >= ctx.cancel_after_bytes) ||
        (ctx.cancel_after_read_polls && ctx.polls_after_reads >= ctx.cancel_after_read_polls);
    if (cancelled) ctx.stopped = true;
    return cancelled;
}

struct Fixture {
    Bytes model;
    Bytes expected_apk;
    std::map<std::string, Bytes> files;
    std::size_t expected_count{};
};

Fixture fixture(const fs::path& model_path, const fs::path& apk_path) {
    Fixture value;
    value.model = read_file(model_path);
    value.expected_apk = read_file(apk_path);
    const auto doc = Json::parse(value.model.begin(), value.model.end());
    need(doc.at("schema") == "gg-android-player-assembly-input/1", "TEST_MODEL");
    auto insert = [&](const Json& row) {
        const auto name = row.at("path").get<std::string>();
        need(!name.empty() && name.find("..") == std::string::npos && name.front() != '/', "TEST_PATH");
        auto data = read_file(model_path.parent_path() / fs::path(name));
        need(row.at("bytes") == data.size() && row.at("sha256") == gg::android_player::sha256(data), "TEST_INPUT_HASH");
        need(value.files.emplace(name, std::move(data)).second, "TEST_DUPLICATE");
    };
    insert(doc.at("dex"));
    for (const auto& row : doc.at("resources")) insert(row);
    for (const auto& row : doc.at("assets")) insert(row);
    value.expected_count = value.files.size() + 2;
    return value;
}

struct Call {
    Context context;
    gg_apk_callbacks_v1 callbacks{};
    gg_apk_request_v1 request{};
    gg_apk_result_v1 result{};

    explicit Call(const Fixture& fixture) {
        context.files = &fixture.files;
        for (const auto& [name, bytes] : fixture.files) {
            (void)name;
            context.expected_reads += std::max<std::size_t>(1, (bytes.size() + 4095) / 4096);
        }
        callbacks = {GG_ANDROID_PLAYER_PRIVATE_ABI_V1, sizeof(callbacks), &context, read_cb, write_cb, cancel_cb};
        request.abi_version = GG_ANDROID_PLAYER_PRIVATE_ABI_V1;
        request.struct_size = sizeof(request);
        request.model_bytes = fixture.model.data();
        request.model_length = fixture.model.size();
        const auto hash = raw_hash(fixture.model);
        std::copy(hash.begin(), hash.end(), request.model_sha256);
        request.input_budget = GG_ANDROID_PLAYER_MAX_BYTES;
        request.output_budget = GG_ANDROID_PLAYER_MAX_BYTES;
        request.callbacks = &callbacks;
        result.abi_version = GG_ANDROID_PLAYER_PRIVATE_ABI_V1;
        result.struct_size = sizeof(result);
    }

    gg_apk_status run() { return gg_android_player_private_assemble_v1(&request, &result); }
};

void no_output(const Call& call) {
    need(call.context.output.empty() && call.context.writes == 0 && call.result.bytes_written == 0 &&
         call.result.output_may_exist == 0 && call.context.callbacks_after_stop == 0, "TEST_UNEXPECTED_OUTPUT");
}

void test_all(const Fixture& fixture) {
    {
        Call call(fixture);
        need(call.run() == GG_APK_OK && call.result.status == GG_APK_OK && call.result.stage == GG_APK_STAGE_DONE,
             "TEST_SUCCESS");
        need(call.context.output == fixture.expected_apk && call.result.bytes_written == fixture.expected_apk.size() &&
             call.result.files_written == fixture.expected_count, "TEST_CLI_BYTES_OR_COUNT");
        const auto expected_hash = raw_hash(fixture.expected_apk);
        need(std::equal(expected_hash.begin(), expected_hash.end(), call.result.output_sha256), "TEST_OUTPUT_HASH");
        need(call.result.output_may_exist == 1 && call.result.reserved == 0, "TEST_SUCCESS_RECEIPT");
        std::cout << "success_matches_cli: ok\n";
    }
    {
        Call call(fixture); call.request.model_sha256[0] ^= 1;
        need(call.run() == GG_APK_MODEL_HASH_MISMATCH, "TEST_MODEL_HASH"); no_output(call);
        need(call.result.stage == GG_APK_STAGE_MODEL, "TEST_MODEL_STAGE");
    }
    {
        Call call(fixture); call.context.missing = "classes.dex";
        need(call.run() == GG_APK_INPUT_MISSING, "TEST_MISSING"); no_output(call);
        need(call.result.stage == GG_APK_STAGE_READ, "TEST_MISSING_STAGE");
    }
    {
        Call call(fixture); call.context.corrupt = "classes.dex";
        need(call.run() == GG_APK_INPUT_HASH_MISMATCH, "TEST_INPUT_HASH_MISMATCH"); no_output(call);
        need(call.result.stage == GG_APK_STAGE_READ, "TEST_INPUT_HASH_STAGE");
    }
    {
        Call call(fixture); call.context.fail_read = true;
        need(call.run() == GG_APK_INPUT_READ_FAILED, "TEST_READ_FAILURE"); no_output(call);
        need(call.result.stage == GG_APK_STAGE_READ, "TEST_READ_STAGE");
    }
    {
        Call call(fixture); call.context.zero_read = true;
        need(call.run() == GG_APK_INPUT_READ_FAILED, "TEST_ZERO_READ"); no_output(call);
    }
    {
        Call call(fixture); call.context.fail_write = true;
        need(call.run() == GG_APK_OUTPUT_WRITE_FAILED, "TEST_WRITE_FAILURE");
        need(call.result.stage == GG_APK_STAGE_WRITE && call.result.output_may_exist == 1 &&
             call.result.bytes_written == call.context.output.size() && call.context.writes == 1 &&
             call.context.callbacks_after_stop == 0, "TEST_WRITE_RECEIPT");
    }
    {
        Call call(fixture); call.context.invalid_write_count = true;
        need(call.run() == GG_APK_OUTPUT_WRITE_FAILED && call.result.stage == GG_APK_STAGE_WRITE &&
             call.result.output_may_exist == 1 && call.result.bytes_written == 0 &&
             call.context.callbacks_after_stop == 0, "TEST_INVALID_WRITE_COUNT");
    }
    {
        Call call(fixture); call.context.cancel_after_write = true;
        need(call.run() == GG_APK_CANCELLED, "TEST_WRITE_CANCEL");
        need(call.result.bytes_written == call.context.output.size() && call.result.output_may_exist == 1 &&
             call.result.stage == GG_APK_STAGE_WRITE && call.context.callbacks_after_stop == 0, "TEST_CANCEL_RECEIPT");
    }
    {
        // 最后一笔写入才出现取消，不能返回成功回执或再调用宿主回调。
        Call call(fixture); call.context.cancel_after_bytes = fixture.expected_apk.size();
        need(call.run() == GG_APK_CANCELLED && call.result.stage == GG_APK_STAGE_WRITE,
             "TEST_FINAL_WRITE_CANCEL");
        need(call.context.output == fixture.expected_apk && call.result.bytes_written == call.context.output.size() &&
             call.result.output_may_exist == 1 && call.context.callbacks_after_stop == 0, "TEST_FINAL_CANCEL_RECEIPT");
    }
    {
        // 最后一条资源读取和校验完成后，精确在组装器文件校验阶段请求取消。
        Call call(fixture); call.context.cancel_after_read_polls = 6;
        need(call.run() == GG_APK_CANCELLED && call.result.stage == GG_APK_STAGE_ASSEMBLE,
             "TEST_VALIDATE_CANCEL");
        need(call.context.polls_after_reads == 6 && call.context.callbacks_after_stop == 0,
             "TEST_VALIDATE_CANCEL_CALLBACK");
        no_output(call);
    }
    {
        Call call(fixture); call.context.cancel_now = true;
        need(call.run() == GG_APK_CANCELLED, "TEST_EARLY_CANCEL"); no_output(call);
    }
    {
        Call call(fixture); call.request.input_budget = 1;
        need(call.run() == GG_APK_INPUT_BUDGET_EXCEEDED, "TEST_INPUT_BUDGET"); no_output(call);
    }
    {
        // 非游戏闭包名称在任何读取回调之前被拒绝。
        Call call(fixture);
        auto json = Json::parse(fixture.model.begin(), fixture.model.end());
        json["assets"][0]["path"] = "private/secret.bin";
        const auto text = json.dump();
        const Bytes altered(text.begin(), text.end());
        call.request.model_bytes = altered.data();
        call.request.model_length = altered.size();
        const auto hash = raw_hash(altered);
        std::copy(hash.begin(), hash.end(), call.request.model_sha256);
        need(call.run() == GG_APK_MODEL_INVALID && call.context.reads == 0, "TEST_ASSET_SCOPE");
        no_output(call);
    }
    {
        Call call(fixture); call.request.output_budget = 1;
        need(call.run() == GG_APK_OUTPUT_BUDGET_EXCEEDED, "TEST_OUTPUT_BUDGET");
        need(call.result.stage == GG_APK_STAGE_WRITE && call.result.bytes_written == call.context.output.size(),
             "TEST_OUTPUT_BUDGET_COUNT");
    }
    {
        Call call(fixture); call.request.abi_version++;
        need(call.run() == GG_APK_ABI_INVALID, "TEST_REQUEST_ABI"); no_output(call);
    }
    {
        Call call(fixture); call.request.struct_size = sizeof(call.request) - 1;
        need(call.run() == GG_APK_ABI_INVALID, "TEST_REQUEST_SIZE"); no_output(call);
    }
    {
        Call call(fixture); call.callbacks.struct_size = sizeof(call.callbacks) - 1;
        need(call.run() == GG_APK_ABI_INVALID, "TEST_CALLBACK_SIZE"); no_output(call);
    }
    {
        Call call(fixture); call.callbacks.abi_version++;
        need(call.run() == GG_APK_ABI_INVALID, "TEST_CALLBACK_ABI"); no_output(call);
    }
    {
        Call call(fixture); call.result.struct_size = sizeof(call.result) - 1;
        const auto original = call.result;
        need(call.run() == GG_APK_ABI_INVALID && call.result.struct_size == original.struct_size &&
             call.context.writes == 0 && call.context.reads == 0, "TEST_RESULT_SIZE");
    }
    {
        Call call(fixture); call.result.abi_version++;
        need(call.run() == GG_APK_ABI_INVALID && call.context.writes == 0 && call.context.reads == 0,
             "TEST_RESULT_ABI");
    }
    {
        Call call(fixture);
        struct ExtendedRequest { gg_apk_request_v1 prefix; std::uint64_t tail; } request{call.request, 0x1234};
        struct ExtendedResult { gg_apk_result_v1 prefix; std::uint64_t tail; } result{call.result, 0x5678};
        request.prefix.struct_size = sizeof(request);
        result.prefix.struct_size = sizeof(result);
        need(gg_android_player_private_assemble_v1(&request.prefix, &result.prefix) == GG_APK_OK &&
             request.tail == 0x1234 && result.tail == 0x5678 && call.context.output == fixture.expected_apk,
             "TEST_EXTENDED_STRUCT");
    }
    std::cout << "failure_boundaries: ok\n";
}
} // namespace

int main(int argc, char** argv) {
    try {
        need(argc == 3, "usage: package_c_tests <assembly-input.json> <cli-unsigned.apk>");
        test_all(fixture(argv[1], argv[2]));
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
