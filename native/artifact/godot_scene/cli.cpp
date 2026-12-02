// 开发入口消费两个 document.read 的 data。正式 Artifact 调用直接传入受信快照状态。
#include "artifact/godot_scene/scene_writer.hpp"

#include <filesystem>
#include <fstream>
#include <iostream>
#include <utility>

namespace {
namespace fs = std::filesystem;
namespace godot = gg::artifact::godot;

gg::Json read_document(const fs::path& path) {
    constexpr std::size_t limit = 2 * 1024 * 1024;
    const auto size = fs::file_size(path);
    gg::require(size > 0 && size <= limit, "LIMIT_EXCEEDED");
    std::ifstream file(path, std::ios::binary);
    std::string bytes(static_cast<std::size_t>(size), '\0');
    file.read(bytes.data(), static_cast<std::streamsize>(size));
    gg::require(file.good() && file.peek() == std::char_traits<char>::eof() && !file.bad(), "IO_ERROR");
    return gg::parse(bytes, limit);
}

gg::Document document(const gg::Json& response) {
    const auto& body = response.at("body");
    const auto expected = gg::text(response.at("contentHash"));
    // 使用 Core 版本存储的相同正文表示校验两个开发输入。
    gg::require(gg::hash(body.dump()) == expected, "HASH_MISMATCH");
    return {gg::text(response.at("documentId")), gg::text(response.at("versionId")),
            gg::text(response.at("kind")), expected, response.at("schemaVersion").get<int>(), body};
}

void write_new_directory(const fs::path& output, const std::map<std::string, std::string>& files) {
    // 只创建新目录，在失败时按相反顺序清理本次创建的文件与目录。
    // 路径来自 emitter，只接受调用方掌控的本机父目录；正式产物需由 Artifact 提交。
    gg::require(fs::create_directory(output), "OUTPUT_EXISTS");
    std::vector<fs::path> created;
    try {
        for (const auto& [relative, bytes] : files) {
            const auto path = output / relative;
            const auto parent = path.parent_path();
            if (parent != output && fs::create_directory(parent)) created.push_back(parent);
            std::ofstream stream(path, std::ios::binary);
            gg::require(stream.is_open(), "IO_ERROR");
            created.push_back(path);
            stream.write(bytes.data(), static_cast<std::streamsize>(bytes.size()));
            stream.close();
            gg::require(stream.good(), "IO_ERROR");
        }
    } catch (...) {
        std::error_code ignored;
        for (auto it = created.rbegin(); it != created.rend(); ++it) fs::remove(*it, ignored);
        fs::remove(output, ignored);
        throw;
    }
}

void run(const fs::path& config_file, const fs::path& scene_file, const fs::path& output) {
    const auto config_response = read_document(config_file);
    const auto scene_response = read_document(scene_file);
    // 修订相等只用于检查示例输入。正式调用持有 Artifact 的 SnapshotReadPort。
    const auto revision = gg::text(config_response.at("revision"));
    (void)gg::decimal(config_response.at("revision"));
    gg::require(scene_response.at("revision") == revision, "SNAPSHOT_REFERENCE_MISSING");
    auto config = document(config_response);
    auto scene = document(scene_response);
    const auto config_id = config.id;
    const auto scene_id = scene.id;
    gg::require(config_id != scene_id, "INVALID_REFERENCE");
    gg::State state;
    state.format = 2;
    state.documents.emplace(config_id, std::move(config));
    state.documents.emplace(scene_id, std::move(scene));

    auto result = godot::emit_scene_project(state, config_id);
    result.files.emplace("gamegen-export/scene-map.json", result.source_map.dump(2) + "\n");
    auto inventory = gg::Json::array();
    for (const auto& [path, bytes] : result.files) {
        inventory.push_back({{"file", path}, {"bytes", bytes.size()}, {"sha256", gg::hash(bytes)}});
    }
    write_new_directory(output, result.files);
    std::cout << gg::Json{{"stage", "scene_files_written"}, {"profileId", godot::profile_id},
                         {"targetExactVersion", godot::exact_version}, {"files", inventory}}.dump(2) << '\n';
}
}

int main(int argc, char** argv) {
    if (argc != 4) {
        std::cerr << "Usage: gg-godot-scene-writer export-data.json scene-data.json new-directory\n";
        return 2;
    }
    try {
        run(fs::path(argv[1]), fs::path(argv[2]), fs::path(argv[3]));
        return 0;
    } catch (const godot::Rejection& error) {
        std::cerr << gg::Json{{"code", error.code}, {"documentId", error.document_id},
                             {"sourcePath", error.source_path}}.dump() << '\n';
    } catch (const gg::Error& error) {
        std::cerr << error.code << '\n';
    } catch (const gg::Json::exception&) {
        std::cerr << "INVALID_MESSAGE\n";
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
    }
    return 1;
}
