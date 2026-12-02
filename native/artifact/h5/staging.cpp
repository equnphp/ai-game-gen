#include "artifact/h5/staging.hpp"

#include "platform/platform.hpp"

#include <algorithm>
#include <array>
#include <map>
#include <utility>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

namespace gg::artifact::h5 {
namespace {
#ifdef _WIN32
constexpr std::size_t chunk_size = 64 * 1024;

std::string utf8_path(const std::filesystem::path& path) {
    const auto bytes = path.u8string();
    return {reinterpret_cast<const char*>(bytes.data()), bytes.size()};
}

std::string path_key(std::string_view path) {
    std::string key(path);
    for (auto& ch : key) {
        if (ch >= 'A' && ch <= 'Z') ch = static_cast<char>(ch - 'A' + 'a');
    }
    return key;
}

void verify_segment(std::string_view segment) {
    require(!segment.empty() && segment.size() <= 255 && segment.front() != '.' &&
        segment.back() != '.', "INVALID_PATH");
    // H5 输出采用便携 URL 段，禁止转义百分号、分隔符、设备名和 Windows 数据流语法。
    for (char ch : segment) {
        require((ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') ||
            (ch >= '0' && ch <= '9') || ch == '-' || ch == '_' || ch == '.', "INVALID_PATH");
    }
    const auto base = path_key(segment.substr(0, segment.find('.')));
    const bool device_port = base.size() == 4 && (base.starts_with("com") || base.starts_with("lpt")) &&
        base.back() >= '0' && base.back() <= '9';
    require(base != "con" && base != "prn" && base != "aux" && base != "nul" && !device_port, "INVALID_PATH");
}

std::string_view mime(std::string_view name) {
    const auto dot = name.rfind('.');
    require(dot != std::string_view::npos, "UNSUPPORTED_FILE_TYPE");
    const auto extension = path_key(name.substr(dot));
    if (extension == ".html") return "text/html; charset=utf-8";
    if (extension == ".js") return "text/javascript; charset=utf-8";
    if (extension == ".wasm") return "application/wasm";
    if (extension == ".json") return "application/json";
    if (extension == ".bin") return "application/octet-stream";
    if (extension == ".txt") return "text/plain; charset=utf-8";
    throw Error("UNSUPPORTED_FILE_TYPE");
}

struct Name {
    std::string spelling;
    bool directory;
};

void register_path(std::map<std::string, Name>& names, std::string_view path) {
    require(!path.empty() && path.size() <= 512, "INVALID_PATH");
    std::size_t start = 0;
    while (true) {
        const auto slash = path.find('/', start);
        const bool directory = slash != std::string_view::npos;
        const auto end = directory ? slash : path.size();
        verify_segment(path.substr(start, end - start));
        std::string prefix(path.substr(0, end));
        auto [entry, fresh] = names.try_emplace(path_key(prefix), Name{prefix, directory});
        // 重复声明同一目录合法。禁止大小写别名、同名文件和文件占用目录路径。
        require(fresh || (directory && entry->second.directory && entry->second.spelling == prefix), "PATH_CONFLICT");
        if (!directory) return;
        start = end + 1;
    }
}

struct PlannedFile {
    PackageFile file;
    std::string sha256;
};

struct Plan {
    std::vector<std::string> directories;
    std::vector<PlannedFile> files;
    FileInventory inventory;
};

std::string digest(std::string_view bytes, const std::function<void()>& check) {
    Hasher hasher;
    while (!bytes.empty()) {
        check();
        const auto count = std::min(chunk_size, bytes.size());
        hasher.update(bytes.substr(0, count));
        bytes.remove_prefix(count);
    }
    return hasher.finish();
}

Plan plan_files(std::span<const PackageFile> files, const std::function<void()>& check) {
    std::map<std::string, Name> names;
    register_path(names, file_manifest_name);
    std::uint64_t payload_bytes = 0;
    std::map<std::string_view, PackageFile> ordered;
    for (const auto& file : files) {
        check();
        register_path(names, file.relative_path);
        require(file.bytes.size() <= development_budget - payload_bytes, "LIMIT_EXCEEDED");
        payload_bytes += file.bytes.size();
        ordered.emplace(file.relative_path, file);
    }
    require(!ordered.empty(), "INVALID_MESSAGE");

    Plan result;
    for (const auto& [key, name] : names) {
        if (name.directory) result.directories.push_back(name.spelling);
    }
    // 同一前缀严格先于子项，便于按序创建和反序清理。
    std::sort(result.directories.begin(), result.directories.end());
    Json rows = Json::array();
    for (const auto& [path, file] : ordered) {
        const auto slash = path.find_last_of('/');
        const auto type = mime(slash == std::string_view::npos ? path : path.substr(slash + 1));
        auto hash = digest(file.bytes, check);
        rows.push_back({{"path", path}, {"bytes", file.bytes.size()}, {"sha256", hash}, {"mime", type}});
        result.files.push_back({file, std::move(hash)});
    }
    auto raw = Json{{"format", "gg-h5-file-manifest/1"}, {"targetProfileId", "h5-v1"},
        {"targetLayout", "gg-h5-static-graph1-dev/1"}, {"targetRulesetHash", development_ruleset},
        {"files", std::move(rows)}}.dump();
    require(raw.size() <= development_budget - payload_bytes, "LIMIT_EXCEEDED");
    const auto total = payload_bytes + raw.size();
    auto hash = digest(raw, check);
    result.inventory = {std::move(raw), std::move(hash), total};
    return result;
}

struct Handle {
    HANDLE value = INVALID_HANDLE_VALUE;
    Handle() = default;
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    ~Handle() { reset(); }
    void reset() noexcept {
        if (value != INVALID_HANDLE_VALUE) CloseHandle(std::exchange(value, INVALID_HANDLE_VALUE));
    }
};

struct OwnedPath {
    std::filesystem::path path;
    bool owned = false;
};

struct Directory {
    OwnedPath entry;
    Handle handle;
};

void create_directory(Directory& directory) {
    auto& [path, owned] = directory.entry;
    require(CreateDirectoryW(path.c_str(), nullptr), "STAGING_DIRECTORY_UNAVAILABLE");
    owned = true;
    // 保留目录句柄且不共享删除权限。所有文件都位于这些已绑定的新目录下。
    directory.handle.value = CreateFileW(path.c_str(), FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    BY_HANDLE_FILE_INFORMATION info{};
    require(directory.handle.value != INVALID_HANDLE_VALUE &&
        GetFileInformationByHandle(directory.handle.value, &info) &&
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) &&
        !(info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT), "INVALID_PATH");
}

void io(bool ok) {
    if (!ok) {
        const DWORD error = GetLastError();
        throw Error(error == ERROR_DISK_FULL || error == ERROR_HANDLE_DISK_FULL ? "STORAGE_FULL" : "IO_ERROR");
    }
}

void write_and_check(OwnedPath& entry, std::string_view bytes, std::string_view expected,
                     const std::function<void()>& check) {
    check();
    Handle file;
    file.value = CreateFileW(entry.path.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
        CREATE_NEW, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    io(file.value != INVALID_HANDLE_VALUE);
    entry.owned = true;

    std::size_t offset = 0;
    while (offset < bytes.size()) {
        check();
        DWORD count = 0;
        io(WriteFile(file.value, bytes.data() + offset,
            static_cast<DWORD>(std::min(chunk_size, bytes.size() - offset)), &count, nullptr) != 0);
        require(count != 0, "IO_ERROR");
        offset += count;
    }
    io(FlushFileBuffers(file.value) != 0);
    BY_HANDLE_FILE_INFORMATION info{};
    io(GetFileInformationByHandle(file.value, &info) != 0);
    require(info.nNumberOfLinks == 1 && !(info.dwFileAttributes &
        (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)), "INVALID_PATH");
    LARGE_INTEGER size{};
    io(GetFileSizeEx(file.value, &size) != 0);
    require(size.QuadPart == static_cast<LONGLONG>(bytes.size()), "HASH_MISMATCH");

    // 从独占句柄读回已刷新数据，不重新解析路径或接受同名替代文件。
    LARGE_INTEGER zero{};
    io(SetFilePointerEx(file.value, zero, nullptr, FILE_BEGIN) != 0);
    Hasher hash;
    std::array<char, chunk_size> buffer{};
    offset = 0;
    while (offset < bytes.size()) {
        check();
        DWORD count = 0;
        io(ReadFile(file.value, buffer.data(),
            static_cast<DWORD>(std::min(chunk_size, bytes.size() - offset)), &count, nullptr) != 0);
        require(count != 0, "HASH_MISMATCH");
        offset += count;
        hash.update({buffer.data(), count});
    }
    require(hash.finish() == expected, "HASH_MISMATCH");
}
#endif
}

struct StagedPackage::Impl {
    std::filesystem::path directory;
    FileInventory inventory;
#ifdef _WIN32
    RootGrant root;
    std::function<void()> check;
    std::vector<Directory> directories;
    std::vector<OwnedPath> files;
    bool handed_off = false;

    Impl(const std::filesystem::path& private_root, const Plan& plan, const std::function<void()>& require_grant)
        : directory(private_root / ("h5-stage-" + random_uuid())), inventory(plan.inventory),
          root(utf8_path(private_root)), check(require_grant),
          directories(plan.directories.size() + 1), files(plan.files.size() + 1) {
        directories.front().entry.path = directory;
        for (std::size_t i = 0; i < plan.directories.size(); ++i) {
            directories[i + 1].entry.path = directory / plan.directories[i];
        }
        for (std::size_t i = 0; i < plan.files.size(); ++i) {
            files[i].path = directory / plan.files[i].file.relative_path;
        }
        files.back().path = directory / file_manifest_name;
    }

    ~Impl() {
        if (handed_off) return;
        // 失败时只清理本任务排他创建的路径，保留别的目录、文件和旧产物。
        for (auto& file : files) {
            if (file.owned) DeleteFileW(file.path.c_str());
        }
        for (auto it = directories.rbegin(); it != directories.rend(); ++it) {
            it->handle.reset();
            if (it->entry.owned) RemoveDirectoryW(it->entry.path.c_str());
        }
    }

    void write(const Plan& plan) {
        ULARGE_INTEGER available{};
        check();
        io(GetDiskFreeSpaceExW(directory.parent_path().c_str(), &available, nullptr, nullptr) != 0);
        require(available.QuadPart >= inventory.total_bytes, "STORAGE_FULL");
        for (auto& directory : directories) {
            check();
            create_directory(directory);
        }
        for (std::size_t i = 0; i < plan.files.size(); ++i) {
            write_and_check(files[i], plan.files[i].file.bytes, plan.files[i].sha256, check);
        }
        write_and_check(files.back(), inventory.manifest_bytes, inventory.manifest_sha256, check);
        check();
    }
#endif
};

StagedPackage::StagedPackage(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
StagedPackage::~StagedPackage() = default;

std::unique_ptr<StagedPackage> StagedPackage::write(const std::filesystem::path& private_root,
    std::string_view ruleset_hash, std::span<const PackageFile> files, const std::function<void()>& require_grant) {
    require(ruleset_hash == development_ruleset, "TARGET_RULESET_MISMATCH");
    require(static_cast<bool>(require_grant), "PERMISSION_DENIED");
    require_grant();
#ifdef _WIN32
    const auto plan = plan_files(files, require_grant);
    auto impl = std::make_unique<Impl>(private_root.lexically_normal(), plan, require_grant);
    impl->write(plan);
    return std::unique_ptr<StagedPackage>(new StagedPackage(std::move(impl)));
#else
    (void)private_root;
    (void)files;
    // 此交接中的开发打包器绑定仅登记 Windows x64。
    throw Error("PROFILE_UNAVAILABLE");
#endif
}

const std::filesystem::path& StagedPackage::directory() const noexcept { return impl_->directory; }
const FileInventory& StagedPackage::inventory() const noexcept { return impl_->inventory; }

std::filesystem::path StagedPackage::take_directory() {
#ifdef _WIN32
    require(!impl_->handed_off, "INVALID_STATE");
    impl_->check();
    auto directory = impl_->directory;
    // 交接前松开目录句柄。宿主提交时仍需独立核对原输出授权。
    for (auto it = impl_->directories.rbegin(); it != impl_->directories.rend(); ++it) it->handle.reset();
    impl_->handed_off = true;
    return directory;
#else
    throw Error("PROFILE_UNAVAILABLE");
#endif
}
}
