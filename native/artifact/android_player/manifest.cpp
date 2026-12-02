#include "package.hpp"
#include "android_binary.hpp"

#include <algorithm>
#include <array>
#include <string_view>

namespace gg::android_player {
namespace {
using binary::Bytes;
using binary::header;
using binary::string_pool;
using binary::u16;
using binary::u32;
constexpr std::uint32_t none = 0xffffffff;
constexpr std::string_view android_uri = "http://schemas.android.com/apk/res/android";
constexpr std::string_view player = "org.gamegen.player.PlayerActivity";

struct FrameworkAttribute {
    std::string_view name;
    std::uint32_t id;
};

// 资源映射只绑定 android 命名空间中的这些固定属性。
constexpr std::array framework{
    FrameworkAttribute{"theme", 0x01010000}, FrameworkAttribute{"label", 0x01010001},
    FrameworkAttribute{"icon", 0x01010002}, FrameworkAttribute{"name", 0x01010003},
    FrameworkAttribute{"debuggable", 0x0101000f}, FrameworkAttribute{"exported", 0x01010010},
    FrameworkAttribute{"screenOrientation", 0x0101001e}, FrameworkAttribute{"minSdkVersion", 0x0101020c},
    FrameworkAttribute{"versionCode", 0x0101021b}, FrameworkAttribute{"versionName", 0x0101021c},
    FrameworkAttribute{"targetSdkVersion", 0x01010270}, FrameworkAttribute{"allowBackup", 0x01010280},
    FrameworkAttribute{"usesCleartextTraffic", 0x010104ec},
    FrameworkAttribute{"compileSdkVersion", 0x01010572}, FrameworkAttribute{"compileSdkVersionCodename", 0x01010573},
};

class Tree {
public:
    struct Attribute {
        std::uint32_t name;
        std::uint32_t ns;
        std::uint32_t raw;
        std::uint8_t type;
        std::uint32_t data;
    };

    Tree() {
        for (const auto& entry : framework) str(entry.name);
        uri_ = str(android_uri);
        prefix_ = str("android");
    }

    Attribute string(std::string_view name, std::string_view value, bool ns = true) {
        const auto index = str(value);
        return {str(name), ns ? uri_ : none, index, 3, index};
    }

    Attribute number(std::string_view name, std::uint32_t value, bool ns = true) {
        return {str(name), ns ? uri_ : none, none, 0x10, value};
    }

    Attribute boolean(std::string_view name, bool value) {
        return {str(name), uri_, none, 0x12, value ? none : 0};
    }

    Attribute reference(std::string_view name, std::uint32_t value) {
        return {str(name), uri_, none, 1, value};
    }

    void begin_namespace() { xmlns(0x0100); }
    void end_namespace() { xmlns(0x0101); }

    void start(std::string_view element, std::vector<Attribute> attributes = {}) {
        std::sort(attributes.begin(), attributes.end(), [](const auto& a, const auto& b) {
            return a.name < b.name;
        });
        node(0x0102, 36u + static_cast<std::uint32_t>(20 * attributes.size()));
        u32(elements_, none); // 元素名无命名空间，只有框架属性使用 android URI。
        u32(elements_, str(element));
        u16(elements_, 20);
        u16(elements_, 20);
        u16(elements_, static_cast<std::uint16_t>(attributes.size()));
        for (int i = 0; i < 3; ++i) u16(elements_, 0); // 无 XML ID/class/style 特殊索引。
        for (const auto& attr : attributes) {
            u32(elements_, attr.ns);
            u32(elements_, attr.name);
            u32(elements_, attr.raw);
            u16(elements_, 8);
            elements_.push_back(0);
            elements_.push_back(attr.type);
            u32(elements_, attr.data);
        }
    }

    void end(std::string_view element) {
        node(0x0103, 24);
        u32(elements_, none);
        u32(elements_, str(element));
    }

    Bytes encode() const {
        const auto pool = string_pool(string_values_);
        const auto map_bytes = 8u + static_cast<std::uint32_t>(4 * framework.size());
        Bytes output;
        header(output, 3, 8, static_cast<std::uint32_t>(8 + pool.size() + map_bytes + elements_.size()));
        output.insert(output.end(), pool.begin(), pool.end());
        header(output, 0x0180, 8, map_bytes);
        for (const auto& entry : framework) u32(output, entry.id);
        output.insert(output.end(), elements_.begin(), elements_.end());
        return output;
    }

private:
    std::vector<std::string> string_values_;
    std::uint32_t uri_{};
    std::uint32_t prefix_{};
    Bytes elements_;

    std::uint32_t str(std::string_view value) {
        const auto found = std::find(string_values_.begin(), string_values_.end(), value);
        if (found != string_values_.end()) return static_cast<std::uint32_t>(found - string_values_.begin());
        string_values_.emplace_back(value);
        return static_cast<std::uint32_t>(string_values_.size() - 1);
    }

    void node(std::uint16_t type, std::uint32_t length) {
        header(elements_, type, 16, length);
        u32(elements_, 1);
        u32(elements_, none);
    }

    void xmlns(std::uint16_t type) {
        node(type, 24);
        u32(elements_, prefix_);
        u32(elements_, uri_);
    }
};
} // namespace

Bytes make_manifest(const Manifest& manifest) {
    Tree tree;
    tree.begin_namespace();
    tree.start("manifest", {
        tree.number("versionCode", manifest.version_code),
        tree.string("versionName", manifest.version_name),
        tree.number("compileSdkVersion", 36),
        tree.string("compileSdkVersionCodename", "16"),
        tree.string("package", manifest.package_id, false),
        tree.number("platformBuildVersionCode", 36, false),
        tree.number("platformBuildVersionName", 16, false),
    });
    tree.start("uses-sdk", {tree.number("minSdkVersion", 26), tree.number("targetSdkVersion", 36)});
    tree.end("uses-sdk");
    tree.start("application", {
        tree.reference("theme", 0x0103022f), tree.reference("label", 0x7f040000),
        tree.reference("icon", 0x7f030000), tree.boolean("debuggable", manifest.debuggable),
        tree.boolean("allowBackup", false), tree.boolean("usesCleartextTraffic", false),
    });
    std::vector attrs{tree.string("name", player), tree.boolean("exported", true)};
    if (manifest.orientation != Orientation::unspecified) {
        attrs.push_back(tree.number("screenOrientation", manifest.orientation == Orientation::portrait ? 1 : 0));
    }
    tree.start("activity", std::move(attrs));
    tree.start("intent-filter");
    tree.start("action", {tree.string("name", "android.intent.action.MAIN")});
    tree.end("action");
    tree.start("category", {tree.string("name", "android.intent.category.LAUNCHER")});
    tree.end("category");
    tree.end("intent-filter");
    tree.end("activity");
    tree.end("application");
    tree.end("manifest");
    tree.end_namespace();
    return tree.encode();
}

} // namespace gg::android_player
