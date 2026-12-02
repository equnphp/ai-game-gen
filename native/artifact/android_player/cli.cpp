#include "package.hpp"

#include <nlohmann/json.hpp>

#include <filesystem>
#include <fstream>
#include <iostream>
#include <limits>
#include <stdexcept>
#include <string_view>

#if defined(_WIN32)
#include <fcntl.h>
#include <io.h>
#endif

namespace {
using namespace gg::android_player;
using Json = nlohmann::json;
namespace fs = std::filesystem;
constexpr std::uint64_t limit = 268435456;

void need(bool value, const char* message) {
    if (!value) throw std::runtime_error(message);
}

void keys(const Json& object, std::initializer_list<std::string_view> names) {
    need(object.is_object() && object.size() == names.size(), "APK_MODEL_SHAPE");
    for (auto name : names) need(object.contains(name), "APK_MODEL_SHAPE");
}

std::vector<std::uint8_t> read_regular(const fs::path& path, std::uint64_t maximum) {
    need(fs::is_regular_file(fs::symlink_status(path)), "APK_INPUT_TYPE");
    const auto size = fs::file_size(path);
    need(size <= maximum, "APK_SIZE_LIMIT");
    std::ifstream input(path, std::ios::binary);
    need(input.good(), "APK_INPUT_READ");
    std::vector<std::uint8_t> content(static_cast<std::size_t>(size));
    if (!content.empty()) input.read(reinterpret_cast<char*>(content.data()), static_cast<std::streamsize>(size));
    need(input.good() && input.peek() == std::char_traits<char>::eof(), "APK_INPUT_READ");
    return content;
}

Json parse_canonical(std::span<const std::uint8_t> data) {
    // 紧凑有序的本机模型杜绝重复键、模糊数值编码和同义替换。
    auto value = Json::parse(data.begin(), data.end());
    const std::string canonical = value.dump();
    need(canonical.size() == data.size() &&
        std::string_view(canonical) == std::string_view(reinterpret_cast<const char*>(data.data()), data.size()),
        "APK_MODEL_CANONICAL");
    return value;
}

bool relative_name(std::string_view name) {
    if (name.empty() || name.size() > 512 || name.front() == '/') return false;
    for (std::size_t start = 0;;) {
        auto end = name.find('/', start);
        const bool final = end == std::string_view::npos;
        if (final) end = name.size();
        const auto segment = name.substr(start, end - start);
        if (segment.empty() || segment.front() == '.' || segment.back() == '.') return false;
        for (char c : segment) {
            if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.')) return false;
        }
        if (final) return true;
        start = end + 1;
    }
}

File load(const fs::path& root, const Json& descriptor, std::uint64_t& remaining) {
    keys(descriptor, {"path", "bytes", "sha256"});
    auto name = descriptor.at("path").get<std::string>();
    need(relative_name(name), "APK_ASSET_PATH");
    const auto size = descriptor.at("bytes");
    need(size.is_number_unsigned() && size.get<std::uint64_t>() <= remaining, "APK_SIZE_LIMIT");
    auto bytes = read_regular(root / fs::path(name), size.get<std::uint64_t>());
    need(bytes.size() == size.get<std::uint64_t>(), "APK_INPUT_SIZE");
    remaining -= bytes.size();
    return {std::move(name), descriptor.at("sha256").get<std::string>(), std::move(bytes)};
}

Package input_model(const fs::path& descriptor, std::string_view expected) {
    const auto content = read_regular(descriptor, limit);
    need(sha256(content) == expected, "APK_MODEL_HASH");
    auto body = parse_canonical(content);
    keys(body, {"schema", "manifest", "dex", "resources", "assets"});
    need(body.at("schema") == "gg-android-player-assembly-input/1", "APK_MODEL_VERSION");
    const auto& meta = body.at("manifest");
    keys(meta, {"applicationId", "versionCode", "versionName", "label", "orientation", "debuggable"});
    const auto version = meta.at("versionCode");
    need(version.is_number_unsigned() && version.get<std::uint64_t>() <= std::numeric_limits<std::uint32_t>::max(), "APK_VERSION_CODE");
    const auto orientation = meta.at("orientation").get<std::string>();
    need(orientation == "auto" || orientation == "portrait" || orientation == "landscape", "APK_ORIENTATION");
    const auto direction = orientation == "auto" ? Orientation::unspecified
        : orientation == "portrait" ? Orientation::portrait : Orientation::landscape;
    Package model;
    model.manifest = Manifest{
        meta.at("applicationId").get<std::string>(),
        meta.at("versionName").get<std::string>(),
        meta.at("label").get<std::string>(),
        version.get<std::uint32_t>(),
        direction,
        meta.at("debuggable").get<bool>(),
    };
    auto remaining = limit;
    const auto root = descriptor.parent_path();
    model.dex = load(root, body.at("dex"), remaining);
    const auto& resources = body.at("resources");
    const auto& assets = body.at("assets");
    need(resources.is_array() && resources.size() == 7 && assets.is_array() && assets.size() <= 65525, "APK_MODEL_SET");
    for (const auto& entry : resources) model.resources.push_back(load(root, entry, remaining));
    for (const auto& entry : assets) model.assets.push_back(load(root, entry, remaining));
    return model;
}

int run(const fs::path& descriptor, std::string_view expected) {
    try {
        const auto model = input_model(descriptor, expected);
#if defined(_WIN32)
        need(_setmode(_fileno(stdout), _O_BINARY) != -1, "APK_WRITE");
#endif
        assemble_unsigned(model, std::cout);
        return 0;
    } catch (const std::exception& e) {
        std::cerr << e.what() << '\n';
        return 1;
    }
}
} // namespace

#if defined(_WIN32)
int wmain(int argc, wchar_t** argv) {
    if (argc != 3) {
        std::cerr << "gg-android-player-assemble <model-json> <sha256:model>\n";
        return 2;
    }
    const std::wstring_view wide(argv[2]);
    const std::string hash(wide.begin(), wide.end());
    return run(argv[1], hash);
}
#else
int main(int argc, char** argv) {
    if (argc != 3) {
        std::cerr << "gg-android-player-assemble <model-json> <sha256:model>\n";
        return 2;
    }
    return run(argv[1], argv[2]);
}
#endif
