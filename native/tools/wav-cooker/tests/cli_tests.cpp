// wav-cooker 的 CLI 冒烟测试：以真实子进程驱动独立加工器并捕获 stdout 与退出码。
// 用法：gg-wav-cooker-tests <cooker 路径> <audio-wav-vectors 向量目录> <输出根目录>
// 用例：成功；cookerBuild 错；sourceHash 错；sourceBytes 不符；多余参数；输出目录非空；metadataHash 错。
#include "core/schema/value.hpp"

#include <chrono>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <string>
#include <vector>

#ifdef _WIN32
#include <windows.h>
#else
#include <fcntl.h>
#include <sys/wait.h>
#include <unistd.h>
#endif

using namespace gg;
namespace fs = std::filesystem;

namespace {
// 合成的来源身份：只须是小写 UUIDv4，与固定向量里的内容摘要无关。
constexpr auto asset_id = "81100000-0000-4000-8000-0000000000c1";
constexpr auto version_id = "81100000-0000-4000-8000-0000000000c2";

unsigned failures = 0;

void expect(bool condition, const std::string& what) {
    if (!condition) {
        std::cerr << "wav-cooker.cli: " << what << '\n';
        ++failures;
    }
}

std::string read_file(const fs::path& path, const std::string& label) {
    std::ifstream file(path, std::ios::binary);
    expect(bool(file), label + " open");
    return {std::istreambuf_iterator<char>(file), {}};
}

void write_file(const fs::path& path, std::string_view bytes) {
    std::ofstream file(path, std::ios::binary | std::ios::trunc);
    file.write(bytes.data(), static_cast<std::streamsize>(bytes.size()));
    expect(bool(file), "write test input");
}

// 组装一份通过形状校验的请求；用例只覆盖个别字段或参数。
std::string request_bytes(const std::string& build, const std::string& profile,
    const std::string& source_hash, const std::string& source_bytes, const std::string& metadata_hash) {
    const Json source{{"assetId", asset_id}, {"assetVersionId", version_id}, {"sourceHash", source_hash},
        {"sourceBytes", source_bytes}, {"metadataHash", metadata_hash}, {"mediaType", "audio/wav"}};
    const Json request{{"source", source}, {"cookerBuild", build}, {"profileHash", profile}};
    return request.dump();
}

// 每个用例独占一个新输出目录；输出根可能带着上次 CTest 的残留。
fs::path fresh_dir(const fs::path& root, const std::string& name) {
    static const auto start = std::chrono::steady_clock::now().time_since_epoch().count();
    static unsigned counter = 0;
    return root / (name + "-" + std::to_string(start) + "-" + std::to_string(++counter));
}

// stdout 约定单行：只容忍一个尾随换行。
std::string trimmed(std::string bytes) {
    while (!bytes.empty() && (bytes.back() == '\n' || bytes.back() == '\r')) bytes.pop_back();
    return bytes;
}

struct Run {
    int exit_code = -1;
    std::string stdout_bytes;
};

// 所有路径经过宿主的正式九参数入口。额外参数仅由专门的拒绝用例追加。
std::vector<fs::path> cook_args(const fs::path& request, const fs::path& source,
    const fs::path& metadata, const fs::path& output) {
    return {"--cook-whole-wav-v1", "--request", request, "--source", source,
        "--metadata", metadata, "--output", output};
}

#ifdef _WIN32
// CreateProcess 启动 cooker：stdout 重定向到文件，stdin/stderr 丢弃，完整回收退出码。
Run launch(const fs::path& cooker, const std::vector<fs::path>& args, const fs::path& stdout_file) {
    std::wstring command = L"\"" + cooker.wstring() + L"\"";
    for (const auto& item : args) command += L" \"" + item.wstring() + L"\"";
    SECURITY_ATTRIBUTES inherit{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
    const HANDLE output = CreateFileW(stdout_file.c_str(), GENERIC_WRITE, FILE_SHARE_READ, &inherit,
        CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    expect(output != INVALID_HANDLE_VALUE, "open stdout capture");
    const HANDLE sink = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
        &inherit, OPEN_EXISTING, 0, nullptr);
    expect(sink != INVALID_HANDLE_VALUE, "open null sink");
    STARTUPINFOW start{};
    start.cb = sizeof start;
    start.dwFlags = STARTF_USESTDHANDLES;
    start.hStdInput = sink;
    start.hStdOutput = output;
    start.hStdError = sink;
    PROCESS_INFORMATION process{};
    const bool launched = output != INVALID_HANDLE_VALUE && sink != INVALID_HANDLE_VALUE &&
        CreateProcessW(cooker.c_str(), command.data(), nullptr, nullptr, TRUE, 0, nullptr, nullptr, &start,
            &process);
    expect(launched, "launch cooker");
    Run run;
    if (launched) {
        expect(WaitForSingleObject(process.hProcess, 120000) == WAIT_OBJECT_0, "wait for cooker");
        DWORD code = 0;
        expect(GetExitCodeProcess(process.hProcess, &code), "read cooker exit code");
        run.exit_code = static_cast<int>(code);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    if (output != INVALID_HANDLE_VALUE) CloseHandle(output);
    if (sink != INVALID_HANDLE_VALUE) CloseHandle(sink);
    run.stdout_bytes = read_file(stdout_file, "captured stdout");
    return run;
}
#else
// POSIX 分支：fork + dup2 重定向 stdout 到文件，execv 后按 waitpid 回收退出码。
Run launch(const fs::path& cooker, const std::vector<fs::path>& args, const fs::path& stdout_file) {
    const auto pid = fork();
    expect(pid >= 0, "fork cooker");
    if (pid == 0) {
        const auto out = open(stdout_file.c_str(), O_WRONLY | O_CREAT | O_TRUNC, 0644);
        const auto sink = open("/dev/null", O_RDWR);
        dup2(out, STDOUT_FILENO);
        dup2(sink, STDIN_FILENO);
        dup2(sink, STDERR_FILENO);
        std::vector<std::string> storage;
        storage.push_back(cooker.string());
        for (const auto& item : args) storage.push_back(item.string());
        std::vector<char*> argv;
        for (auto& item : storage) argv.push_back(item.data());
        argv.push_back(nullptr);
        execv(storage.front().c_str(), argv.data());
        _exit(127);
    }
    int status = 0;
    expect(waitpid(pid, &status, 0) == pid, "wait for cooker");
    Run run;
    run.exit_code = WIFEXITED(status) ? WEXITSTATUS(status) : -1;
    run.stdout_bytes = read_file(stdout_file, "captured stdout");
    return run;
}
#endif

void expect_line(const Run& run, const std::string& line, const std::string& label) {
    expect(run.stdout_bytes == line || run.stdout_bytes == line + "\n",
        label + " stdout: \"" + trimmed(run.stdout_bytes) + "\"");
}

// 通用失败用例：写请求文件、启动 cooker，核对退出码与单行状态 JSON。
void expect_failure(const fs::path& cooker, const fs::path& root, const std::string& name,
    const std::string& request, const fs::path& source, const fs::path& metadata,
    const std::string& expected_code, int expected_exit) {
    const auto request_file = root / (name + ".request.json");
    write_file(request_file, request);
    const auto output = fresh_dir(root, name);
    const auto run = launch(cooker, cook_args(request_file, source, metadata, output), root / (name + ".stdout.txt"));
    expect(run.exit_code == expected_exit, name + " exit code: " + std::to_string(run.exit_code));
    expect_line(run, "{\"code\":\"" + expected_code + "\"}", name);
    // 失败路径不得留下输出目录。
    expect(!fs::exists(output), name + " leaves no output directory");
}
}

int main(int argc, char** argv) {
    if (argc != 4) {
        std::cerr << "usage: gg-wav-cooker-tests <cooker> <vectors-dir> <output-root>\n";
        return 2;
    }
    try {
        const fs::path cooker(argv[1]), vectors(argv[2]), root(argv[3]);
        std::error_code ignored;
        fs::create_directories(root, ignored);
        const auto wav = read_file(vectors / "golden.wav", "golden.wav");
        const auto metadata = read_file(vectors / "golden.metadata.json", "golden.metadata.json");
        // 请求里的 cookerBuild 由测试程序读取 cooker 原字节自算；cooker 自身的第二道身份检查用同一值。
        const auto build = hash(read_file(cooker, "cooker executable"));
        const auto profile = hash("wav-cooker-cli-profile");
        const auto source_hash = hash(wav), metadata_hash = hash(metadata);
        const auto source_bytes = std::to_string(wav.size());
        const auto source_path = vectors / "golden.wav", metadata_path = vectors / "golden.metadata.json";

        // 成功：三文件存在、stdout OK、键以 sha256: 开头、pcmBytes 与文件长度一致、cookKey 等于 preimage 摘要。
        {
            // 输出路径包含中文和空格，用同一用例验证宽字符 argv 与宿主引号传递。
            const auto output = fresh_dir(root, "success") / fs::path(u8"音频 加工");
            const auto request = root / "success.request.json";
            write_file(request, request_bytes(build, profile, source_hash, source_bytes, metadata_hash));
            const auto run = launch(cooker, cook_args(request, source_path, metadata_path, output),
                root / "success.stdout.txt");
            expect(run.exit_code == 0, "success exit code: " + std::to_string(run.exit_code));
            const auto line = trimmed(run.stdout_bytes);
            expect(line.find('\n') == std::string::npos, "success stdout is a single line");
            Json status;
            const bool parsed = [&] {
                try {
                    status = parse(line);
                    return true;
                } catch (const Error&) {
                    return false;
                }
            }();
            expect(parsed && status.is_object() && status.size() == 4, "success stdout json shape");
            if (parsed && status.is_object() && status.size() == 4) {
                expect(text(status.at("code")) == "OK", "success stdout code");
                const auto buffer_key = text(status.at("bufferKey")), cook_key = text(status.at("cookKey"));
                expect(buffer_key.starts_with("sha256:") && cook_key.starts_with("sha256:"), "keys prefixed");
                const auto audio = read_file(output / "audio.json", "audio.json");
                const auto pcm = read_file(output / "pcm.f32le", "pcm.f32le");
                const auto preimage = read_file(output / "cook-key-preimage.json", "cook-key-preimage.json");
                const auto descriptor = parse(audio);
                // audio.json 的 cookKey 等于 preimage 文件摘要，也与 stdout 一致。
                expect(text(descriptor.at("cookKey")) == cook_key, "descriptor cookKey matches stdout");
                expect(hash(preimage) == cook_key, "preimage digest matches cookKey");
                expect(hash(parse(audio).dump()) == buffer_key, "bufferKey matches descriptor digest");
                const auto expected_pcm =
                    decimal(descriptor.at("once").at("frames")) * descriptor.at("channels").get<std::uint64_t>() * 4;
                expect(pcm.size() == expected_pcm, "pcm file length matches descriptor");
                expect(text(status.at("pcmBytes")) == std::to_string(pcm.size()), "stdout pcmBytes matches file");
                expect(!fs::exists(output / "audio.json.partial") && !fs::exists(output / "pcm.f32le.partial") &&
                    !fs::exists(output / "cook-key-preimage.json.partial"), "no partial files left");
            }
        }
        // cookerBuild 错：请求声明的摘要与实际可执行文件不符。
        expect_failure(cooker, root, "wrong-build",
            request_bytes(hash("another-executable"), profile, source_hash, source_bytes, metadata_hash),
            source_path, metadata_path, "COOKER_BUILD_MISMATCH", 3);
        // sourceHash 错。
        expect_failure(cooker, root, "wrong-source-hash",
            request_bytes(build, profile, hash("another-source"), source_bytes, metadata_hash),
            source_path, metadata_path, "HASH_MISMATCH", 3);
        // metadataHash 错。
        expect_failure(cooker, root, "wrong-metadata-hash",
            request_bytes(build, profile, source_hash, source_bytes, hash("another-metadata")),
            source_path, metadata_path, "HASH_MISMATCH", 3);
        // sourceBytes 与实际字节数不符。
        expect_failure(cooker, root, "wrong-source-bytes",
            request_bytes(build, profile, source_hash, "123", metadata_hash),
            source_path, metadata_path, "SOURCE_SIZE_MISMATCH", 3);
        auto invalid = parse(request_bytes(build, profile, source_hash, source_bytes, metadata_hash));
        invalid["source"]["sourceBytes"] = 123;
        expect_failure(cooker, root, "wrong-source-bytes-type", invalid.dump(),
            source_path, metadata_path, "INVALID_REQUEST", 3);
        // 输出目录非空：先放一个文件再运行。
        {
            const auto output = fresh_dir(root, "busy-output");
            fs::create_directories(output, ignored);
            write_file(output / "occupied.txt", "keep");
            const auto request = root / "busy-output.request.json";
            write_file(request, request_bytes(build, profile, source_hash, source_bytes, metadata_hash));
            const auto run = launch(cooker, cook_args(request, source_path, metadata_path, output),
                root / "busy-output.stdout.txt");
            expect(run.exit_code == 3, "busy output exit code: " + std::to_string(run.exit_code));
            expect_line(run, "{\"code\":\"OUTPUT_NOT_EMPTY\"}", "busy output");
            expect(fs::exists(output / "occupied.txt"), "pre-existing file untouched");
        }
        // 多余参数须按 INVALID_ARGS 拒绝。
        {
            const auto request = root / "extra-arg.request.json";
            write_file(request, request_bytes(build, profile, source_hash, source_bytes, metadata_hash));
            auto args = cook_args(request, source_path, metadata_path, fresh_dir(root, "extra-arg"));
            args.emplace_back("--extra");
            const auto run = launch(cooker, args, root / "extra-arg.stdout.txt");
            expect(run.exit_code == 2, "extra arg exit code: " + std::to_string(run.exit_code));
            expect_line(run, "{\"code\":\"INVALID_ARGS\"}", "extra arg");
        }
        if (failures != 0) {
            std::cerr << "wav-cooker.cli: " << failures << " checks failed\n";
            return 1;
        }
        std::cout << "wav-cooker cli passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << "wav-cooker.cli: " << error.what() << '\n';
        return 1;
    }
}
