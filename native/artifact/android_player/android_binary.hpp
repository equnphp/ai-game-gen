#pragma once

#include <cstddef>
#include <cstdint>
#include <string_view>
#include <vector>

namespace gg::android_player::binary {

using Bytes = std::vector<std::uint8_t>;

inline void u16(Bytes& out, std::uint16_t value) {
    out.push_back(static_cast<std::uint8_t>(value));
    out.push_back(static_cast<std::uint8_t>(value >> 8));
}

inline void u32(Bytes& out, std::uint32_t value) {
    u16(out, static_cast<std::uint16_t>(value));
    u16(out, static_cast<std::uint16_t>(value >> 16));
}

inline void header(Bytes& out, std::uint16_t type, std::uint16_t head, std::uint32_t length) {
    u16(out, type);
    u16(out, head);
    u32(out, length);
}

inline void length8(Bytes& out, std::size_t size) {
    if (size > 127) out.push_back(static_cast<std::uint8_t>(0x80 | (size >> 8)));
    out.push_back(static_cast<std::uint8_t>(size));
}

template<class Strings>
Bytes string_pool(const Strings& strings) {
    Bytes offsets;
    Bytes data;
    for (std::string_view text : strings) {
        u32(offsets, static_cast<std::uint32_t>(data.size()));
        std::size_t units = 0;
        for (unsigned char byte : text) {
            if ((byte & 0xc0) != 0x80) units += byte >= 0xf0 ? 2 : 1;
        }
        // 输入已经校验为 UTF-8。Android 同时要求字节数和 UTF-16 代码单元数。
        length8(data, units);
        length8(data, text.size());
        data.insert(data.end(), text.begin(), text.end());
        data.push_back(0);
    }
    while (data.size() % 4 != 0) data.push_back(0);
    constexpr std::uint32_t fixed = 28;
    const auto start = fixed + static_cast<std::uint32_t>(offsets.size());
    Bytes pool;
    header(pool, 1, fixed, start + static_cast<std::uint32_t>(data.size()));
    u32(pool, static_cast<std::uint32_t>(strings.size()));
    u32(pool, 0); // styleCount
    u32(pool, 0x100); // UTF-8，保持模型给定的索引顺序。
    u32(pool, start);
    u32(pool, 0);
    pool.insert(pool.end(), offsets.begin(), offsets.end());
    pool.insert(pool.end(), data.begin(), data.end());
    return pool;
}

} // namespace gg::android_player::binary
