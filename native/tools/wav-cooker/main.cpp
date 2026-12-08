// 独立 WAV 加工器 wav-cooker.exe：H5 WebAudio 路线的受管子进程。
// CLI 严格固定为 9 个参数：
//   wav-cooker.exe --cook-whole-wav-v1 --request REQUEST.json --source SOURCE.wav
//       --metadata METADATA.json --output OUTPUT_DIR
// stdout 只在结束时刻输出一行状态 JSON（不追加换行），失败路径同样单行。
// 退出码：0 成功；1 引擎 gg::Error 或其它异常；2 参数不符；3 合同准入不符；4 读回不符。
#include "engine/audio_wav.hpp"

#include <algorithm>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <string>
#include <string_view>
#include <vector>

#ifdef _WIN32
#include <windows.h>
#else
#include <unistd.h>
#endif

using namespace gg;
namespace fs = std::filesystem;

namespace {
// CLI 层合同错误：与引擎的 gg::Error 区分，携带约定的退出码与状态码。
struct CliError : std::runtime_error {
    int exit_code;
    std::string code;
    CliError(int exit, const char* status) : std::runtime_error(status), exit_code(exit), code(status) {}
};

// stdout 约定单行且无换行；每条路径只允许一次输出。
int emit(const char* code, int exit_code) {
    std::cout << "{\"code\":\"" << code << "\"}";
    std::cout.flush();
    return exit_code;
}

int emit_ok(const std::string& buffer_key, const std::string& cook_key, std::uint64_t pcm_bytes) {
    std::cout << "{\"code\":\"OK\",\"bufferKey\":\"" << buffer_key << "\",\"cookKey\":\"" << cook_key
        << "\",\"pcmBytes\":\"" << pcm_bytes << "\"}";
    std::cout.flush();
    return 0;
}

// 读取整份文件；超过上限按调用方给定的状态码与退出码拒绝，打不开等环境故障留给 COOK_FAILED。
std::string read_limited(const fs::path& path, std::uintmax_t maximum, const char* oversize_code,
    int oversize_exit = 3) {
    std::error_code failure;
    if (!fs::is_regular_file(path, failure)) throw std::runtime_error("input is not a regular file");
    const auto size = fs::file_size(path, failure);
    if (failure) throw std::runtime_error("cannot stat input");
    if (size > maximum) throw CliError(oversize_exit, oversize_code);
    std::ifstream file(path, std::ios::binary);
    if (!file) throw std::runtime_error("cannot open input");
    std::string bytes(static_cast<std::size_t>(size), '\0');
    // 按打开前的长度为读取设置上限，输入文件在读期间变化时拒绝。
    file.read(bytes.data(), static_cast<std::streamsize>(size));
    if (!file || file.peek() != std::char_traits<char>::eof() || file.bad())
        throw std::runtime_error("input size changed while reading");
    return bytes;
}

// 先写 *.partial 再改名：改名成功后才算正式输出。
void write_bytes(const fs::path& path, std::string_view bytes) {
    std::ofstream file(path, std::ios::binary | std::ios::trunc);
    file.exceptions(std::ios::badbit | std::ios::failbit);
    try {
        file.write(bytes.data(), static_cast<std::streamsize>(bytes.size()));
        file.close();
    } catch (const std::ios::failure&) {
        throw std::runtime_error("cannot write output file");
    }
}

// 第二道身份检查需要本进程真实加载的可执行文件路径。
fs::path self_executable() {
#ifdef _WIN32
    std::wstring buffer(32768, L'\0');
    const auto size = GetModuleFileNameW(nullptr, buffer.data(), static_cast<DWORD>(buffer.size()));
    if (size == 0 || size >= buffer.size()) throw std::runtime_error("cannot locate own executable");
    return fs::path(buffer.substr(0, size));
#else
    std::vector<char> buffer(4096);
    const auto length = readlink("/proc/self/exe", buffer.data(), buffer.size() - 1);
    if (length <= 0) throw std::runtime_error("cannot locate own executable");
    return fs::path(std::string(buffer.data(), static_cast<std::size_t>(length)));
#endif
}

// 通过形状校验的请求；字段格式用 gg 的 content_hash/uuid 严格核对。
struct Request {
    std::string cooker_build, profile_hash, source_bytes;
    runtime::WavCookSource source;
};

Request parse_request(const std::string& bytes) {
    // 请求文件本身超过 16 KiB 一律按形状不符处理。
    if (bytes.size() > 16 * 1024) throw CliError(3, "INVALID_REQUEST");
    try {
        const auto document = parse(bytes);
        // 顶层恰好是 source、cookerBuild、profileHash 三个键，没有多余键。
        require(document.is_object() && document.size() == 3 && document.contains("source") &&
            document.contains("cookerBuild") && document.contains("profileHash"), "request top keys");
        const auto& body = document.at("source");
        require(body.is_object() && body.size() == 6 && body.contains("assetId") &&
            body.contains("assetVersionId") && body.contains("sourceHash") && body.contains("sourceBytes") &&
            body.contains("metadataHash") && body.contains("mediaType"), "request source keys");
        Request request;
        request.cooker_build = text(document.at("cookerBuild"));
        request.profile_hash = text(document.at("profileHash"));
        request.source.asset_id = text(body.at("assetId"));
        request.source.version_id = text(body.at("assetVersionId"));
        request.source.blob_hash = text(body.at("sourceHash"));
        request.source.metadata_hash = text(body.at("metadataHash"));
        require(text(body.at("mediaType")) == "audio/wav", "media type");
        // sourceBytes 必须是十进制字符串；与实际字节数的一致性在来源读入后核对。
        const auto declared = text(body.at("sourceBytes"));
        require(!declared.empty() &&
            std::all_of(declared.begin(), declared.end(), [](char c) { return c >= '0' && c <= '9'; }),
            "source bytes decimal");
        request.source_bytes = declared;
        require(content_hash(request.cooker_build) && content_hash(request.profile_hash) &&
            content_hash(request.source.blob_hash) && content_hash(request.source.metadata_hash), "hash shape");
        require(uuid(request.source.asset_id) && uuid(request.source.version_id), "uuid shape");
        return request;
    } catch (const Error&) {
        throw CliError(3, "INVALID_REQUEST");
    } catch (const Json::exception&) {
        throw CliError(3, "INVALID_REQUEST");
    }
}

using PathChar = fs::path::value_type;

int run(int argc, PathChar** argv) {
    // 文件参数保留原生路径编码，Windows 的中文工作槽不经过控制台代码页。
    if (argc != 10 || fs::path(argv[1]) != "--cook-whole-wav-v1" ||
        fs::path(argv[2]) != "--request" || fs::path(argv[4]) != "--source" ||
        fs::path(argv[6]) != "--metadata" || fs::path(argv[8]) != "--output")
        return emit("INVALID_ARGS", 2);
    const fs::path request_arg(argv[3]), source_arg(argv[5]), metadata_arg(argv[7]), output(argv[9]);
    if (request_arg.empty() || source_arg.empty() || metadata_arg.empty() || output.empty())
        return emit("INVALID_ARGS", 2);

    // —— 输入准入：请求形状 → 来源字节数 → 内容摘要 → cooker 自身身份。——
    auto request = parse_request(read_limited(request_arg, 16 * 1024,
        "INVALID_REQUEST"));
    const auto wav = read_limited(source_arg, 64ULL * 1024 * 1024,
        "SOURCE_SIZE_MISMATCH");
    const auto metadata = read_limited(metadata_arg, 2ULL * 1024 * 1024,
        "HASH_MISMATCH");
    request.source.metadata = metadata;
    // sourceBytes 必须逐字符等于 SOURCE.wav 实际字节数的十进制表示。
    if (request.source_bytes != std::to_string(wav.size())) throw CliError(3, "SOURCE_SIZE_MISMATCH");
    // SHA-256 必须等于请求声明的内容摘要。
    if (hash(wav) != request.source.blob_hash || hash(metadata) != request.source.metadata_hash)
        throw CliError(3, "HASH_MISMATCH");
    // 第二道身份检查：读自身可执行文件原字节算 SHA-256，必须等于 request.cookerBuild。
    try {
        runtime::check_cooker_build(request.cooker_build,
            read_limited(self_executable(), 256ULL * 1024 * 1024, "COOKER_BUILD_MISMATCH"));
    } catch (const Error&) {
        throw CliError(3, "COOKER_BUILD_MISMATCH");
    }

    // —— 加工：复用引擎的整段 cooker；引擎抛出的 gg::Error 由 main 映射为退出码 1。——
    const auto cook = runtime::cook_whole_wav(request.cooker_build, request.profile_hash, request.source, wav);

    // —— 输出：目录必须不存在或为空；只写三个文件；任何失败都不得留下本次输出。——
    bool created_dir = false;
    std::error_code failure;
    if (fs::exists(output, failure)) {
        if (!fs::is_directory(output, failure) || !fs::is_empty(output, failure))
            throw CliError(3, "OUTPUT_NOT_EMPTY");
    } else {
        fs::create_directories(output, failure);
        if (failure) throw std::runtime_error("cannot create output directory");
        created_dir = true;
    }
    const auto descriptor = cook.descriptor.dump();
    const std::vector<std::pair<std::string, std::string_view>> payloads{
        {"audio.json", descriptor},
        {"pcm.f32le", cook.pcm.pcm},
        {"cook-key-preimage.json", cook.preimage},
    };
    std::vector<fs::path> written;
    const auto cleanup = [&] {
        std::error_code ignored;
        for (const auto& path : written) fs::remove(path, ignored);
        for (const auto& item : payloads) fs::remove(output / (item.first + ".partial"), ignored);
        if (created_dir) fs::remove(output, ignored);
    };
    try {
        for (const auto& item : payloads) {
            const auto partial = output / (item.first + ".partial");
            write_bytes(partial, item.second);
            fs::rename(partial, output / item.first);
            written.push_back(output / item.first);
        }
        // —— 读回核对：描述符摘要、PCM 长度与预像摘要都必须与内存中的加工结果一致。——
        const auto audio = read_limited(output / "audio.json", 4ULL * 1024 * 1024, "READBACK_MISMATCH", 4);
        const auto pcm = read_limited(output / "pcm.f32le", 256ULL * 1024 * 1024, "READBACK_MISMATCH", 4);
        const auto preimage = read_limited(output / "cook-key-preimage.json", 1024ULL * 1024,
            "READBACK_MISMATCH", 4);
        if (pcm != cook.pcm.pcm || hash(preimage) != cook.cook_key || hash(audio) != cook.buffer_key)
            throw CliError(4, "READBACK_MISMATCH");
    } catch (...) {
        cleanup();
        throw;
    }
    return emit_ok(cook.buffer_key, cook.cook_key, cook.pcm.pcm.size());
}
}

#ifdef _WIN32
int wmain(int argc, wchar_t** argv) {
#else
int main(int argc, char** argv) {
#endif
    try {
        return run(argc, argv);
    } catch (const CliError& error) {
        return emit(error.code.c_str(), error.exit_code);
    } catch (const Error& error) {
        return emit(error.code.c_str(), 1);
    } catch (const std::exception&) {
        return emit("COOK_FAILED", 1);
    } catch (...) {
        return emit("COOK_FAILED", 1);
    }
}
