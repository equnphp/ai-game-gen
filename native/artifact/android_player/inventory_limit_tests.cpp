// 使用真实壳输入和合成清单验证组装与玩家读取上限的一致性。
#include "package.hpp"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <sstream>
#include <stdexcept>
#include <streambuf>
#include <string>
#include <vector>

namespace {
using namespace gg::android_player;
using Json = nlohmann::json;
namespace fs = std::filesystem;
constexpr std::size_t inventory_limit = 1024 * 1024;
constexpr std::size_t fixture_limit = 256 * 1024 * 1024;

void need(bool condition, const char* message) {
    if (!condition) throw std::runtime_error(message);
}

std::vector<std::uint8_t> read_file(const fs::path& path) {
    need(fs::is_regular_file(fs::symlink_status(path)), "TEST_FIXTURE_FILE");
    const auto size = fs::file_size(path);
    need(size <= fixture_limit, "TEST_FIXTURE_SIZE");
    std::ifstream input(path, std::ios::binary);
    need(input.good(), "TEST_FIXTURE_READ");
    std::vector<std::uint8_t> result(static_cast<std::size_t>(size));
    if (!result.empty()) input.read(reinterpret_cast<char*>(result.data()), static_cast<std::streamsize>(size));
    need(input.good() && input.peek() == std::char_traits<char>::eof(), "TEST_FIXTURE_READ");
    return result;
}

File load_file(const fs::path& root, const Json& row) {
    const auto path = row.at("path").get<std::string>();
    need(!path.empty() && path.find("..") == std::string::npos && path.front() != '/', "TEST_FIXTURE_PATH");
    auto bytes = read_file(root / fs::path(path));
    const auto hash = sha256(bytes);
    need(row.at("bytes") == bytes.size() && row.at("sha256") == hash, "TEST_FIXTURE_HASH");
    return File{path, hash, std::move(bytes)};
}

Package fixture(const fs::path& model_path) {
    const auto raw = read_file(model_path);
    const auto json = Json::parse(raw.begin(), raw.end());
    need(json.at("schema") == "gg-android-player-assembly-input/1", "TEST_FIXTURE_SCHEMA");
    const auto& meta = json.at("manifest");
    const auto orientation = meta.at("orientation").get<std::string>();
    need(orientation == "auto" || orientation == "portrait" || orientation == "landscape", "TEST_FIXTURE_ORIENTATION");
    Package result;
    result.manifest = Manifest{
        meta.at("applicationId").get<std::string>(), meta.at("versionName").get<std::string>(),
        meta.at("label").get<std::string>(), meta.at("versionCode").get<std::uint32_t>(),
        orientation == "auto" ? Orientation::unspecified : orientation == "portrait" ? Orientation::portrait
                                                                                     : Orientation::landscape,
        meta.at("debuggable").get<bool>()};
    const auto root = model_path.parent_path();
    result.dex = load_file(root, json.at("dex"));
    for (const auto& row : json.at("resources")) result.resources.push_back(load_file(root, row));
    for (const auto& row : json.at("assets")) result.assets.push_back(load_file(root, row));
    return result;
}

// 不缓存 APK 内容：只记录实际被公开组装接口写出的字节数。
class Counter final : public std::streambuf {
public:
    std::size_t bytes = 0;
private:
    std::streamsize xsputn(const char*, std::streamsize count) override {
        if (count > 0) bytes += static_cast<std::size_t>(count);
        return count;
    }
    int_type overflow(int_type ch) override {
        if (!traits_type::eq_int_type(ch, traits_type::eof())) ++bytes;
        return traits_type::not_eof(ch);
    }
};

std::size_t manifest_index(const Package& package) {
    for (std::size_t index = 0; index < package.assets.size(); ++index) {
        if (package.assets[index].path == "assets/game/file-manifest.json") return index;
    }
    throw std::runtime_error("TEST_FIXTURE_INVENTORY");
}

void set_manifest(Package& package, std::size_t index, Json& inventory) {
    auto& rows = inventory.at("files");
    std::sort(rows.begin(), rows.end(), [](const Json& a, const Json& b) {
        return a.at("path").get<std::string>() < b.at("path").get<std::string>();
    });
    const auto text = inventory.dump();
    auto& file = package.assets[index];
    file.bytes.assign(text.begin(), text.end());
    file.sha256 = sha256(file.bytes);
}

void assert_assembled(const Package& package, const char* label) {
    Counter counter;
    std::ostream stream(&counter);
    const auto receipt = assemble_unsigned(package, stream);
    need(stream.good() && counter.bytes > 0 && receipt.bytes == counter.bytes, "TEST_ASSEMBLY_FAILED");
    std::cout << label << ": bytes=" << counter.bytes << '\n';
}

void boundary_test(const Package& original) {
    auto package = original;
    const auto index = manifest_index(package);
    const auto& manifest = package.assets[index];
    auto inventory = Json::parse(manifest.bytes.begin(), manifest.bytes.end());
    need(inventory.at("files").is_array() && inventory.dump().size() < inventory_limit,
         "TEST_FIXTURE_INVENTORY");
    auto& rows = inventory.at("files");
    std::size_t length = inventory.dump().size();
    const std::vector<std::uint8_t> empty;
    const auto empty_hash = sha256(empty);
    Json first_over;
    std::string first_over_path;
    for (std::size_t count = 0; count < 20000; ++count) {
        char name[32];
        const int written = std::snprintf(name, sizeof(name), "bulk/item%08zu.bin", count);
        need(written > 0 && static_cast<std::size_t>(written) < sizeof(name), "TEST_PATH");
        Json row{{"path", name}, {"bytes", 0u}, {"sha256", empty_hash}, {"mime", "application/octet-stream"}};
        const auto added = row.dump().size() + (rows.empty() ? 0 : 1);
        if (length + added > inventory_limit) {
            first_over = std::move(row);
            first_over_path = std::string("assets/game/") + name;
            break;
        }
        rows.push_back(std::move(row));
        package.assets.push_back(File{std::string("assets/game/") + name, empty_hash, {}});
        length += added;
    }
    need(!first_over.is_null() && inventory_limit - length < 512, "TEST_BOUNDARY_NOT_REACHED");
    // 延长最后一个文件名，精确覆盖玩家允许的最大字节数。
    const auto gap = inventory_limit - length;
    need(!rows.empty() && !package.assets.empty(), "TEST_BOUNDARY_NOT_REACHED");
    auto last_path = rows.back().at("path").get<std::string>();
    const auto extension = last_path.rfind(".bin");
    need(extension != std::string::npos && gap <= 200, "TEST_BOUNDARY_NOT_REACHED");
    last_path.insert(extension, gap, 'x');
    rows.back()["path"] = last_path;
    package.assets.back().path = "assets/game/" + last_path;
    length += gap;
    set_manifest(package, index, inventory);
    need(package.assets[index].bytes.size() == inventory_limit && length == inventory_limit, "TEST_BOUNDARY_UNDER");
    assert_assembled(package, "at_limit");

    rows.push_back(std::move(first_over));
    package.assets.push_back(File{std::move(first_over_path), empty_hash, {}});
    set_manifest(package, index, inventory);
    need(package.assets[index].bytes.size() > inventory_limit, "TEST_BOUNDARY_OVER");
    Counter counter;
    std::ostream stream(&counter);
    bool rejected = false;
    try {
        (void)assemble_unsigned(package, stream);
    } catch (const std::runtime_error& error) {
        need(std::string(error.what()) == "APK_GAME_INVENTORY_SIZE", "TEST_WRONG_ERROR");
        rejected = true;
    }
    need(rejected, "TEST_EXPECTED_REJECTION");
    need(counter.bytes == 0, "TEST_PARTIAL_OUTPUT");
    std::cout << "above_limit: rejected_without_output manifest_bytes=" << package.assets[index].bytes.size() << '\n';
}
} // namespace

int main(int argc, char** argv) {
    try {
        need(argc == 2, "usage: inventory_limit_tests <assembly-input.json>");
        const auto model = fixture(fs::path(argv[1]));
        assert_assembled(model, "original_fixture");
        boundary_test(model);
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
