#include "package.hpp"

#include <mbedtls/sha256.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <map>
#include <ostream>
#include <set>
#include <stdexcept>
#include <string_view>

namespace gg::android_player {
namespace {
using CancelCheck = bool (*)(void*) noexcept;
constexpr std::size_t limit = 268435456;
constexpr std::uint16_t utf8_names = 0x0800;
constexpr std::uint16_t zip_date = 33; // 1980-01-01，无主机时区或运行时间变量。
constexpr std::uint16_t zip_version = 20;

void need(bool valid, const char* error) {
    if (!valid) throw std::runtime_error(error);
}

// 取消只由私有宿主传入；旧公开入口不提供检查器，维持既有行为。
void check_cancel(CancelCheck cancelled, void* context) {
    if (cancelled && cancelled(context)) throw std::runtime_error("APK_CANCELLED");
}

bool alpha(char byte) {
    return ('a' <= byte && byte <= 'z') || ('A' <= byte && byte <= 'Z');
}

bool digit(char byte) {
    return '0' <= byte && byte <= '9';
}

bool package_name(std::string_view name) {
    if (name.empty() || name.size() > 127) return false;
    std::size_t dots = 0;
    bool first = true;
    for (char byte : name) {
        if (byte == '.') {
            if (first) return false;
            ++dots;
            first = true;
        } else {
            if (!(alpha(byte) || (!first && (digit(byte) || byte == '_')))) return false;
            first = false;
        }
    }
    return dots > 0 && !first;
}

bool android_string(std::string_view text) {
    // Android StringPool UTF-8 的字节长度和 UTF-16 长度均使用最多 15 位。
    if (text.empty() || text.size() > 32767) return false;
    bool visible = false;
    for (std::size_t i = 0; i < text.size();) {
        const auto first = static_cast<unsigned char>(text[i++]);
        std::uint32_t point = first;
        if (first >= 0x80) {
            const int tail = first >= 0xf0 ? 3 : first >= 0xe0 ? 2 : 1;
            if (first < 0xc2 || first > 0xf4 || text.size() - i < static_cast<std::size_t>(tail)) return false;
            point &= 0x7fu >> (tail + 1);
            for (int n = 0; n < tail; ++n) {
                const auto next = static_cast<unsigned char>(text[i++]);
                if ((next & 0xc0u) != 0x80u) return false;
                point = (point << 6) | (next & 0x3fu);
            }
            constexpr std::array minimum{0u, 0x80u, 0x800u, 0x10000u};
            if (point < minimum[tail] || point > 0x10ffffu || (0xd800u <= point && point <= 0xdfffu)) return false;
        }
        if (point < 0x20 || (0x7f <= point && point < 0xa0) || (point & 0xffffu) >= 0xfffeu) return false;
        visible |= point != 0x20;
    }
    return visible;
}

using View = std::span<const std::uint8_t>;

std::uint32_t little32(View bytes, std::size_t i) {
    return std::uint32_t(bytes[i]) | (std::uint32_t(bytes[i + 1]) << 8)
        | (std::uint32_t(bytes[i + 2]) << 16) | (std::uint32_t(bytes[i + 3]) << 24);
}

std::uint32_t big32(View bytes, std::size_t i) {
    return (std::uint32_t(bytes[i]) << 24) | (std::uint32_t(bytes[i + 1]) << 16)
        | (std::uint32_t(bytes[i + 2]) << 8) | std::uint32_t(bytes[i + 3]);
}

constexpr auto crc_table = [] {
    std::array<std::uint32_t, 256> result{};
    for (std::uint32_t entry = 0; entry < result.size(); ++entry) {
        auto value = entry;
        for (int bit = 0; bit < 8; ++bit) value = (value >> 1) ^ ((value & 1u) ? 0xedb88320u : 0);
        result[entry] = value;
    }
    return result;
}();

std::uint32_t crc(View bytes) {
    std::uint32_t result = 0xffffffff;
    for (auto byte : bytes) result = crc_table[(result ^ byte) & 255] ^ (result >> 8);
    return ~result;
}

struct ResourceFile {
    std::string_view path;
    std::uint32_t png_side;
};

constexpr std::array resources{
    ResourceFile{"res/drawable/player_icon_mark.xml", 0},
    ResourceFile{"res/mipmap-anydpi-v26/player_icon.xml", 0},
    ResourceFile{"res/mipmap-mdpi-v4/player_icon.png", 48},
    ResourceFile{"res/mipmap-hdpi-v4/player_icon.png", 72},
    ResourceFile{"res/mipmap-xhdpi-v4/player_icon.png", 96},
    ResourceFile{"res/mipmap-xxhdpi-v4/player_icon.png", 144},
    ResourceFile{"res/mipmap-xxxhdpi-v4/player_icon.png", 192},
};

void validate_png(View image, std::uint32_t side) {
    constexpr std::array<std::uint8_t, 8> magic{137, 80, 78, 71, 13, 10, 26, 10};
    need(image.size() >= 45 && std::equal(magic.begin(), magic.end(), image.begin()), "APK_ICON_PNG");
    need(big32(image, 8) == 13 && big32(image, 12) == 0x49484452
        && big32(image, 16) == side && big32(image, 20) == side, "APK_ICON_DIMENSIONS");
    bool pixels = false;
    for (std::size_t i = 8; i < image.size();) {
        need(image.size() - i >= 12, "APK_ICON_PNG");
        const auto length = static_cast<std::size_t>(big32(image, i));
        need(length <= image.size() - i - 12, "APK_ICON_PNG");
        const auto kind = big32(image, i + 4);
        need(crc(image.subspan(i + 4, length + 4)) == big32(image, i + length + 8), "APK_ICON_PNG_CRC");
        i += length + 12;
        pixels |= kind == 0x49444154; // IDAT
        if (kind == 0x49454e44) {
            need(length == 0 && i == image.size() && pixels, "APK_ICON_PNG");
            return;
        }
    }
    need(false, "APK_ICON_PNG");
}

void validate_icon_xml(View bytes) {
    need(bytes.size() >= 8 && little32(bytes, 0) == 0x00080003
        && little32(bytes, 4) == bytes.size(), "APK_ICON_BXML");
}

char lower(char byte) {
    return ('A' <= byte && byte <= 'Z') ? static_cast<char>(byte - 'A' + 'a') : byte;
}

std::string casefold(std::string_view name) {
    std::string folded{name};
    std::transform(folded.begin(), folded.end(), folded.begin(), lower);
    return folded;
}

bool segment(std::string_view name) {
    if (name.empty() || name.size() > 255 || name.front() == '.' || name.back() == '.') return false;
    for (const auto byte : name) {
        if (!(alpha(byte) || digit(byte) || byte == '_' || byte == '-' || byte == '.')) return false;
    }
    const auto stem = casefold(name.substr(0, name.find('.')));
    for (std::string_view device : {"con", "prn", "aux", "nul"}) {
        if (stem == device) return false;
    }
    return !(stem.size() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && digit(stem.back()));
}

struct PathIdentity {
    std::string spelling;
    bool directory;
};

void register_path(std::map<std::string, PathIdentity>& paths, std::string_view path) {
    need(path.size() <= 512, "APK_ASSET_PATH");
    for (std::size_t start = 0;;) {
        auto end = path.find('/', start);
        const bool directory = end != std::string_view::npos;
        if (!directory) end = path.size();
        need(segment(path.substr(start, end - start)), "APK_ASSET_PATH");
        const auto prefix = path.substr(0, end);
        const auto [it, fresh] = paths.try_emplace(casefold(prefix), PathIdentity{std::string(prefix), directory});
        need(fresh || (directory && it->second.directory && it->second.spelling == prefix), "APK_ASSET_ALIAS");
        if (!directory) break;
        start = end + 1;
    }
}

std::string mime(std::string_view name) {
    const auto dot = name.rfind('.');
    if (dot == std::string_view::npos) return {};
    auto extension = std::string(name.substr(dot + 1));
    for (auto& c : extension) {
        if ('A' <= c && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
    }
    static const std::map<std::string, std::string> types = {
        {"bin", "application/octet-stream"}, {"css", "text/css"}, {"html", "text/html"},
        {"jpeg", "image/jpeg"}, {"jpg", "image/jpeg"}, {"js", "text/javascript"},
        {"json", "application/json"}, {"mp3", "audio/mpeg"}, {"ogg", "audio/ogg"},
        {"png", "image/png"}, {"svg", "image/svg+xml"}, {"txt", "text/plain"},
        {"wasm", "application/wasm"}, {"wav", "audio/wav"}, {"webp", "image/webp"},
    };
    if (const auto it = types.find(extension); it != types.end()) return it->second;
    return {};
}

void check_game_inventory(const std::vector<File>& assets) {
    constexpr std::string_view prefix = "assets/game/";
    const File* manifest = nullptr;
    std::map<std::string_view, const File*> game;
    for (const auto& file : assets) {
        if (file.path == "assets/game/file-manifest.json") {
            need(!manifest, "APK_GAME_INVENTORY");
            manifest = &file;
        } else if (std::string_view(file.path).starts_with(prefix)) {
            need(game.emplace(std::string_view(file.path).substr(prefix.size()), &file).second, "APK_GAME_INVENTORY");
        }
    }
    need(manifest != nullptr, "APK_GAME_INVENTORY");
    // 固定玩家壳冷启动最多读取 1 MiB；组装前拒绝壳必然无法打开的清单。
    need(manifest->bytes.size() <= 1024 * 1024, "APK_GAME_INVENTORY_SIZE");
    const auto inventory = nlohmann::json::parse(manifest->bytes.begin(), manifest->bytes.end());
    const auto canonical = inventory.dump();
    need(std::string_view(canonical) == std::string_view(
            reinterpret_cast<const char*>(manifest->bytes.data()), manifest->bytes.size()),
        "APK_GAME_INVENTORY");
    const auto& rows = inventory.at("files");
    need(rows.is_array() && rows.size() == game.size(), "APK_GAME_INVENTORY");
    for (const auto& row : rows) {
        need(row.is_object() && row.size() == 4 && row.contains("path") && row.contains("bytes")
            && row.contains("sha256") && row.contains("mime"), "APK_GAME_INVENTORY");
        const auto name = row.at("path").get<std::string>();
        const auto found = game.find(name);
        need(found != game.end(), "APK_GAME_INVENTORY");
        const auto& file = *found->second;
        const auto claimed = row.at("mime").get<std::string>();
        const auto expected = mime(name);
        need(row.at("bytes").is_number_unsigned() && row.at("bytes") == file.bytes.size()
            && row.at("sha256") == file.sha256 && !expected.empty()
            && (claimed == expected || ((expected.starts_with("text/") || expected == "application/json"
                    || expected == "image/svg+xml") && claimed == expected + "; charset=utf-8")),
            "APK_GAME_INVENTORY");
        game.erase(found);
    }
    need(game.empty(), "APK_GAME_INVENTORY");
}

void validate(const Package& package, CancelCheck cancelled, void* context) {
    check_cancel(cancelled, context);
    const auto& identity = package.manifest;
    need(package_name(identity.package_id), "APK_APPLICATION_ID");
    need(identity.version_code > 0 && identity.version_code <= 2147483647, "APK_VERSION_CODE");
    need(android_string(identity.version_name) && android_string(identity.label), "APK_DISPLAY_STRING");
    need(identity.orientation == Orientation::unspecified || identity.orientation == Orientation::portrait
        || identity.orientation == Orientation::landscape, "APK_ORIENTATION");
    const auto& dex = package.dex;
    constexpr std::array<std::uint8_t, 8> dex_magic{'d','e','x','\n','0','3','8','\0'};
    need(dex.path == "classes.dex" && dex.bytes.size() >= 112, "APK_DEX");
    need(std::equal(dex_magic.begin(), dex_magic.end(), dex.bytes.begin())
        && little32(dex.bytes, 32) == dex.bytes.size(), "APK_DEX");

    std::size_t bytes = 0;
    auto verify = [&](const File& file) {
        check_cancel(cancelled, context);
        need(file.bytes.size() <= limit - bytes, "APK_SIZE_LIMIT");
        bytes += file.bytes.size();
        need(sha256(file.bytes) == file.sha256, "APK_INPUT_HASH");
        check_cancel(cancelled, context);
    };
    verify(dex);
    need(package.resources.size() == resources.size(), "APK_RESOURCE_SET");
    std::set<std::string_view> names;
    for (const auto& file : package.resources) {
        const auto resource = std::find_if(resources.begin(), resources.end(), [&](ResourceFile entry) {
            return entry.path == file.path;
        });
        need(resource != resources.end() && names.insert(file.path).second, "APK_RESOURCE_SET");
        verify(file);
        if (resource->png_side != 0) validate_png(file.bytes, resource->png_side);
        else validate_icon_xml(file.bytes);
    }

    constexpr auto zip_entries = 65535;
    need(package.assets.size() <= zip_entries - resources.size() - 3, "APK_ZIP_ENTRY_LIMIT");
    std::map<std::string, PathIdentity> paths;
    bool index = false;
    bool inventory = false;
    for (const auto& file : package.assets) {
        need(file.path.starts_with("assets/game/") || file.path.starts_with("assets/licenses/"), "APK_ASSET_SCOPE");
        register_path(paths, file.path);
        verify(file);
        index |= file.path == "assets/game/index.html" && !file.bytes.empty();
        inventory |= file.path == "assets/game/file-manifest.json" && !file.bytes.empty();
    }
    need(index && inventory, "APK_GAME_ENTRY");
    check_cancel(cancelled, context);
    check_game_inventory(package.assets);
    check_cancel(cancelled, context);
}

class Zip {
public:
    explicit Zip(std::ostream& output) : output_(output) {}

    void file(std::string_view name, View contents) {
        Entry entry{name, static_cast<std::uint32_t>(position_), static_cast<std::uint32_t>(contents.size()), crc(contents)};
        const auto offset = position_ + 30 + name.size();
        const auto needed = (4 - (offset & 3)) & 3;
        const auto extra = static_cast<std::uint16_t>(needed == 0 ? 0 : needed + 4);

        u32(0x04034b50);
        u16(zip_version);
        metadata(entry);
        u16(static_cast<std::uint16_t>(name.size()));
        u16(extra);
        append(name);
        if (extra) {
            // ZIP 私有对齐字段，包括字段头。写入固定零字节且所有实际数据 4 字节对齐。
            u16(0x4747);
            u16(static_cast<std::uint16_t>(needed));
            constexpr std::array<std::uint8_t, 3> zero{};
            append(View(zero).first(needed));
        }
        append(contents);
        entries_.push_back(entry);
    }

    AssemblyReceipt finish() {
        const auto central = position_;
        for (const auto& entry : entries_) {
            u32(0x02014b50);
            u16(zip_version);
            u16(zip_version);
            metadata(entry);
            u16(static_cast<std::uint16_t>(entry.name.size()));
            u16(0); // extra
            u16(0); // comment
            u16(0); // disk
            u16(0); // internal attrs
            u32(0); // external attrs
            u32(entry.offset);
            append(entry.name);
        }
        const auto central_size = position_ - central;
        const auto count = static_cast<std::uint16_t>(entries_.size());
        u32(0x06054b50);
        u16(0); // local disk
        u16(0); // central directory disk
        u16(count);
        u16(count);
        u32(static_cast<std::uint32_t>(central_size));
        u32(static_cast<std::uint32_t>(central));
        u16(0);
        output_.flush();
        need(output_.good(), "APK_WRITE");
        return {position_, entries_.size()};
    }

private:
    struct Entry {
        std::string_view name;
        std::uint32_t offset;
        std::uint32_t size;
        std::uint32_t crc;
    };
    std::ostream& output_;
    std::vector<Entry> entries_;
    std::size_t position_{};

    void metadata(const Entry& entry) {
        u16(utf8_names);
        u16(0); // stored
        u16(0); // DOS time
        u16(zip_date);
        u32(entry.crc);
        u32(entry.size);
        u32(entry.size);
    }

    void append(View bytes) {
        need(bytes.size() <= limit - position_, "APK_SIZE_LIMIT");
        if (!bytes.empty()) output_.write(reinterpret_cast<const char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
        need(output_.good(), "APK_WRITE");
        position_ += bytes.size();
    }

    void append(std::string_view name) {
        append(View(reinterpret_cast<const std::uint8_t*>(name.data()), name.size()));
    }

    void u16(std::uint16_t number) {
        const std::array bytes{static_cast<std::uint8_t>(number), static_cast<std::uint8_t>(number >> 8)};
        append(bytes);
    }

    void u32(std::uint32_t number) {
        u16(static_cast<std::uint16_t>(number));
        u16(static_cast<std::uint16_t>(number >> 16));
    }
};
} // namespace

std::string sha256(View bytes) {
    std::array<unsigned char, 32> digest{};
    need(mbedtls_sha256(bytes.data(), bytes.size(), digest.data(), 0) == 0, "APK_HASH_FAILURE");
    constexpr std::string_view hex = "0123456789abcdef";
    std::string text = "sha256:";
    for (auto byte : digest) {
        text.push_back(hex[byte >> 4]);
        text.push_back(hex[byte & 15]);
    }
    return text;
}

namespace detail {
AssemblyReceipt assemble_cancellable(const Package& package, std::ostream& output,
                                     CancelCheck cancelled, void* context) {
    validate(package, cancelled, context);
    const auto manifest = make_manifest(package.manifest);
    const auto table = make_resource_table(package.manifest);
    check_cancel(cancelled, context);
    std::map<std::string_view, View> entries{
        {"AndroidManifest.xml", manifest},
        {"resources.arsc", table},
        {package.dex.path, package.dex.bytes},
    };
    for (const auto& file : package.resources) entries.emplace(file.path, file.bytes);
    for (const auto& file : package.assets) entries.emplace(file.path, file.bytes);
    Zip zip(output);
    for (const auto& [name, content] : entries) {
        check_cancel(cancelled, context);
        zip.file(name, content);
        check_cancel(cancelled, context);
    }
    check_cancel(cancelled, context);
    return zip.finish();
}
} // namespace detail

AssemblyReceipt assemble_unsigned(const Package& package, std::ostream& output) {
    return detail::assemble_cancellable(package, output, nullptr, nullptr);
}

} // namespace gg::android_player
