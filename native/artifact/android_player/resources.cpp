#include "package.hpp"
#include "android_binary.hpp"

#include <array>
#include <string_view>

namespace gg::android_player {
namespace {
using binary::Bytes;
using binary::header;
using binary::string_pool;
using binary::u16;
using binary::u32;

constexpr std::array<std::string_view, 4> type_names{"color", "drawable", "mipmap", "string"};
constexpr std::array<std::string_view, 4> entry_names{
    "player_icon_background", "player_icon_mark", "player_icon", "player_label",
};

constexpr std::array<std::string_view, 7> paths{
    "res/drawable/player_icon_mark.xml", "res/mipmap-mdpi-v4/player_icon.png",
    "res/mipmap-hdpi-v4/player_icon.png", "res/mipmap-xhdpi-v4/player_icon.png",
    "res/mipmap-xxhdpi-v4/player_icon.png", "res/mipmap-xxxhdpi-v4/player_icon.png",
    "res/mipmap-anydpi-v26/player_icon.xml",
};
constexpr std::array<std::uint16_t, 6> densities{160, 240, 320, 480, 640, 0xfffe};

void spec(Bytes& table, std::uint8_t id, std::uint16_t config_count, std::uint32_t flags) {
    header(table, 0x0202, 16, 20);
    table.push_back(id);
    table.push_back(0);
    u16(table, config_count);
    u32(table, 1); // 每种类型只有一个已分配 entry。
    u32(table, flags);
}

void entry(Bytes& table, std::uint8_t id, std::uint8_t type, std::uint32_t data,
    std::uint16_t density = 0)
{
    constexpr std::uint16_t config_size = 64;
    constexpr std::uint16_t head = 20 + config_size;
    constexpr std::uint32_t first = head + 4;
    header(table, 0x0201, head, first + 16);
    table.push_back(id);
    table.push_back(0); // 稠密 32 位 entry offset；无 sparse 和 offset16。
    u16(table, 0);
    u32(table, 1);
    u32(table, first);
    u32(table, config_size);
    table.insert(table.end(), 10, 0);
    u16(table, density); // ResTable_config 偏移 14。
    table.insert(table.end(), config_size - 16, 0);
    u32(table, 0); // 本类型唯一 entry 位于 entriesStart。
    u16(table, 8);
    u16(table, 0); // 简单值，无 bag。
    u32(table, id - 1); // key pool index
    u16(table, 8);
    table.push_back(0);
    table.push_back(type);
    u32(table, data);
}
} // namespace

std::vector<std::uint8_t> make_resource_table(const Manifest& manifest) {
    constexpr std::uint8_t value_string = 3;
    constexpr std::uint8_t value_argb = 0x1c;
    constexpr std::uint32_t density_changed = 0x0100;
    constexpr std::uint16_t package_header = 288;

    auto global_values = std::array<std::string_view, 8>{};
    for (std::size_t i = 0; i < paths.size(); ++i) global_values[i] = paths[i];
    global_values.back() = manifest.label;
    const auto globals = string_pool(global_values);
    const auto types = string_pool(type_names);
    const auto keys = string_pool(entry_names);

    Bytes rows;
    spec(rows, 1, 1, 0);
    entry(rows, 1, value_argb, 0xff243f87);
    spec(rows, 2, 1, 0);
    entry(rows, 2, value_string, 0);
    spec(rows, 3, static_cast<std::uint16_t>(densities.size()), density_changed);
    for (std::size_t i = 0; i < densities.size(); ++i) {
        // minSdk 已是 26，anydpi adaptive 条目不再重复条件；路径保留 -v26。
        entry(rows, 3, value_string, static_cast<std::uint32_t>(i + 1), densities[i]);
    }
    spec(rows, 4, 1, 0);
    entry(rows, 4, value_string, static_cast<std::uint32_t>(global_values.size() - 1));

    const auto key_start = package_header + static_cast<std::uint32_t>(types.size());
    const auto package_size = key_start + static_cast<std::uint32_t>(keys.size() + rows.size());
    Bytes output;
    header(output, 2, 12, 12 + static_cast<std::uint32_t>(globals.size()) + package_size);
    u32(output, 1);
    output.insert(output.end(), globals.begin(), globals.end());
    header(output, 0x0200, package_header, package_size);
    u32(output, 0x7f);
    // 应用 ID 已校验为 ASCII 并留有 NUL；ARSC 包名字段固定 128 UTF-16 单位。
    for (unsigned char c : manifest.package_id) u16(output, c);
    for (auto i = manifest.package_id.size(); i < 128; ++i) u16(output, 0);
    u32(output, package_header);
    u32(output, 0); // lastPublicType
    u32(output, key_start);
    u32(output, 0); // lastPublicKey
    u32(output, 0); // typeIdOffset
    output.insert(output.end(), types.begin(), types.end());
    output.insert(output.end(), keys.begin(), keys.end());
    output.insert(output.end(), rows.begin(), rows.end());
    return output;
}

} // namespace gg::android_player
