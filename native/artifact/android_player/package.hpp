#pragma once

#include <cstddef>
#include <cstdint>
#include <iosfwd>
#include <span>
#include <string>
#include <vector>

namespace gg::android_player {

enum class Orientation { unspecified, portrait, landscape };

struct Manifest {
    std::string package_id;
    std::string version_name;
    std::string label;
    std::uint32_t version_code{};
    Orientation orientation{Orientation::unspecified};
    bool debuggable{};
};

struct File {
    std::string path;
    // 来自已绑定壳模型或由调用方验证的游戏闭包。组装时重新核对实际字节。
    std::string sha256;
    std::vector<std::uint8_t> bytes;
};

struct Package {
    Manifest manifest;
    File dex;
    std::vector<File> resources;
    std::vector<File> assets;
};

struct AssemblyReceipt {
    std::uint64_t bytes;
    std::size_t files;
};

std::string sha256(std::span<const std::uint8_t> bytes);

// 序列化器只接收此固定 APK 玩家模型。调用方提供新建的私有作业流。
AssemblyReceipt assemble_unsigned(const Package& package, std::ostream& output);

// 输入已由 assemble_unsigned 检查。二进制表从有类型的字段构建。
std::vector<std::uint8_t> make_manifest(const Manifest& manifest);
std::vector<std::uint8_t> make_resource_table(const Manifest& manifest);

} // namespace gg::android_player
