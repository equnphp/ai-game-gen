// H5 开发包的私有 staging。输入来源和最终发布由调用方的批准计划与租约管理。
#pragma once

#include "core/schema/value.hpp"

#include <filesystem>
#include <memory>
#include <span>

namespace gg::artifact::h5 {
inline constexpr std::string_view development_ruleset =
    "sha256:3fa6272466d4624013a8f24cb57f9ebd815a5ecddd379bd8a624e1c6282f81f5";
inline constexpr std::string_view file_manifest_name = "file-manifest.json";
inline constexpr std::uint64_t development_budget = 268435456;

struct PackageFile {
    std::string_view relative_path;
    std::string_view bytes;
};

struct FileInventory {
    std::string manifest_bytes;
    std::string manifest_sha256;
    // 包含文件清单本身。清单仅列 payload，避免自指摘要。
    std::uint64_t total_bytes;
};

class StagedPackage {
public:
    // private_root 必须来自已批准的本机输出授权，由宿主解析而非请求体传入。
    // require_grant 持有对应租约，撤销、过期、计划不符或取消时抛错。
    static std::unique_ptr<StagedPackage> write(const std::filesystem::path& private_root,
        std::string_view ruleset_hash, std::span<const PackageFile> files,
        const std::function<void()>& require_grant);
    ~StagedPackage();
    StagedPackage(const StagedPackage&) = delete;
    StagedPackage& operator=(const StagedPackage&) = delete;

    const std::filesystem::path& directory() const noexcept;
    const FileInventory& inventory() const noexcept;
    // 成功返回后由调用方接管清理和最终无覆盖提交。此操作不发布产物。
    std::filesystem::path take_directory();

private:
    struct Impl;
    explicit StagedPackage(std::unique_ptr<Impl> impl);
    std::unique_ptr<Impl> impl_;
};
}
