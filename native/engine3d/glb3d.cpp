#include "engine3d/scene3d.hpp"
#include <algorithm>
#include <cmath>
#include <cstring>
#include <limits>
#include <set>

namespace gg::engine3d {
namespace {
[[noreturn]] void reject(const char* code, const std::string& path) { throw SceneError(code, path); }
std::uint32_t u32(std::span<const std::uint8_t> bytes, std::size_t offset, const std::string& path) {
    if (offset > bytes.size() || bytes.size() - offset < 4) reject("SCENE3D_GLB_TRUNCATED", path);
    return std::uint32_t(bytes[offset]) | (std::uint32_t(bytes[offset + 1]) << 8) |
           (std::uint32_t(bytes[offset + 2]) << 16) | (std::uint32_t(bytes[offset + 3]) << 24);
}
float f32(std::span<const std::uint8_t> bytes, std::size_t offset, const std::string& path) {
    const std::uint32_t bits = u32(bytes, offset, path);
    float result;
    static_assert(sizeof(result) == sizeof(bits));
    std::memcpy(&result, &bits, sizeof(result));
    return result;
}
std::uint64_t u64_from_accessor(std::span<const std::uint8_t> bin, std::size_t offset, int component_type,
                                const std::string& path) {
    if (offset > bin.size()) reject("SCENE3D_GLB_ACCESSOR_RANGE", path);
    if (component_type == 5121) return bin.size() - offset >= 1 ? bin[offset] : throw SceneError("SCENE3D_GLB_ACCESSOR_RANGE", path);
    if (component_type == 5123) {
        if (bin.size() - offset < 2) reject("SCENE3D_GLB_ACCESSOR_RANGE", path);
        return std::uint32_t(bin[offset]) | (std::uint32_t(bin[offset + 1]) << 8);
    }
    if (component_type == 5125) return u32(bin, offset, path);
    reject("SCENE3D_GLB_COMPONENT_TYPE", path);
}
int components(const std::string& type) {
    if (type == "SCALAR") return 1;
    if (type == "VEC2") return 2;
    if (type == "VEC3") return 3;
    if (type == "VEC4" || type == "MAT2") return 4;
    if (type == "MAT3") return 9;
    if (type == "MAT4") return 16;
    return 0;
}
int component_size(int type) {
    if (type == 5120 || type == 5121) return 1;
    if (type == 5122 || type == 5123) return 2;
    if (type == 5125 || type == 5126) return 4;
    return 0;
}
const Json& index(const Json& array, std::int64_t value, const std::string& path) {
    if (value < 0 || static_cast<std::uint64_t>(value) >= array.size()) reject("SCENE3D_GLB_INDEX", path);
    return array.at(static_cast<std::size_t>(value));
}
std::uint64_t decimal(const Json& value, const std::string& path, std::uint64_t maximum = 0xffffffffULL) {
    if (!value.is_number_integer()) reject("SCENE3D_GLB_INTEGER", path);
    const auto signed_value = value.get<std::int64_t>();
    require(signed_value >= 0, "SCENE3D_GLB_INTEGER");
    const auto result = static_cast<std::uint64_t>(signed_value);
    if (result > maximum) reject("SCENE3D_GLB_LIMIT", path);
    return result;
}
}

GlbPreflight preflight_glb(std::span<const std::uint8_t> bytes, const std::string& path) {
    if (bytes.size() < 20 || bytes.size() > 67108864) reject("SCENE3D_GLB_BYTES", path);
    if (u32(bytes, 0, path + "/magic") != 0x46546c67) reject("SCENE3D_GLB_MAGIC", path + "/magic");
    if (u32(bytes, 4, path + "/version") != 2) reject("SCENE3D_GLB_VERSION", path + "/version");
    if (u32(bytes, 8, path + "/length") != bytes.size()) reject("SCENE3D_GLB_LENGTH", path + "/length");

    std::size_t offset = 12;
    Json root;
    std::span<const std::uint8_t> bin;
    bool have_json = false;
    bool have_bin = false;
    while (offset < bytes.size()) {
        if (bytes.size() - offset < 8) reject("SCENE3D_GLB_CHUNK_HEADER", path + "/chunks");
        const std::uint64_t length = u32(bytes, offset, path + "/chunks/length");
        const auto type = u32(bytes, offset + 4, path + "/chunks/type");
        offset += 8;
        if (length % 4 != 0 || length > bytes.size() - offset) reject("SCENE3D_GLB_CHUNK_LENGTH", path + "/chunks");
        const auto chunk = bytes.subspan(offset, static_cast<std::size_t>(length));
        offset += static_cast<std::size_t>(length);
        if (type == 0x4e4f534a) {
            if (have_json) reject("SCENE3D_GLB_JSON_DUPLICATE", path + "/JSON");
            have_json = true;
            std::size_t end = chunk.size();
            while (end > 0 && chunk[end - 1] == ' ') --end;
            if (end == 0 || end > 16 * 1024 * 1024) reject("SCENE3D_GLB_JSON_BYTES", path + "/JSON");
            try { root = parse(std::string_view(reinterpret_cast<const char*>(chunk.data()), end)); }
            catch (const gg::Error&) { throw SceneError("SCENE3D_GLB_JSON", path + "/JSON"); }
        } else if (type == 0x004e4942) {
            if (have_bin) reject("SCENE3D_GLB_BIN_DUPLICATE", path + "/BIN");
            have_bin = true;
            bin = chunk;
        } else reject("SCENE3D_GLB_CHUNK_TYPE", path + "/chunks/type");
    }
    if (!have_json || !root.is_object() || !root.contains("asset") || root.at("asset").value("version", "") != "2.0")
        reject("SCENE3D_GLB_ASSET", path + "/asset");
    if (root.contains("extensionsRequired") && !root.at("extensionsRequired").empty())
        reject("SCENE3D_GLB_EXTENSION_REQUIRED", path + "/extensionsRequired");
    if (root.contains("extensionsUsed") && !root.at("extensionsUsed").empty())
        reject("SCENE3D_GLB_EXTENSION_UNSUPPORTED", path + "/extensionsUsed");
    if (root.contains("images") && !root.at("images").empty())
        reject("SCENE3D_GLB_TEXTURE_COOKER_REQUIRED", path + "/images");
    if (root.contains("textures") && !root.at("textures").empty())
        reject("SCENE3D_GLB_TEXTURE_COOKER_REQUIRED", path + "/textures");
    for (const char* field : {"scenes", "nodes", "meshes", "accessors", "bufferViews", "buffers"})
        if (!root.contains(field) || !root.at(field).is_array()) reject("SCENE3D_GLB_FIELD_REQUIRED", path + "/" + field);
    if (root.at("nodes").empty() || root.at("nodes").size() > 4096 ||
        root.at("meshes").empty() || root.at("meshes").size() > 1024 ||
        root.at("accessors").empty() || root.at("accessors").size() > 10000 ||
        root.at("bufferViews").empty() || root.at("bufferViews").size() > 10000 ||
        root.at("buffers").size() != 1 || root.at("scenes").empty() || root.at("scenes").size() > 256)
        reject("SCENE3D_GLB_COUNTS", path);
    if (!have_bin) reject("SCENE3D_GLB_BIN_REQUIRED", path + "/BIN");

    const Json& buffer = root.at("buffers").at(0);
    if (buffer.contains("uri")) reject("SCENE3D_GLB_EXTERNAL_URI", path + "/buffers/0/uri");
    const auto buffer_bytes = decimal(buffer.at("byteLength"), path + "/buffers/0/byteLength");
    if (buffer_bytes > bin.size() || bin.size() - buffer_bytes > 3)
        reject("SCENE3D_GLB_BUFFER_LENGTH", path + "/buffers/0/byteLength");
    for (std::size_t i = static_cast<std::size_t>(buffer_bytes); i < bin.size(); ++i)
        if (bin[i] != 0) reject("SCENE3D_GLB_BIN_PADDING", path + "/BIN");

    std::vector<std::uint64_t> view_bytes;
    for (std::size_t i = 0; i < root.at("bufferViews").size(); ++i) {
        const auto& view = root.at("bufferViews").at(i);
        const auto p = path + "/bufferViews/" + std::to_string(i);
        if (decimal(view.at("buffer"), p + "/buffer") != 0) reject("SCENE3D_GLB_BUFFER_REFERENCE", p + "/buffer");
        const auto start = decimal(view.value("byteOffset", 0), p + "/byteOffset");
        const auto length = decimal(view.at("byteLength"), p + "/byteLength");
        if (start > buffer_bytes || length > buffer_bytes - start) reject("SCENE3D_GLB_VIEW_RANGE", p);
        if (view.contains("byteStride")) {
            const auto stride = decimal(view.at("byteStride"), p + "/byteStride");
            if (stride < 4 || stride > 252 || stride % 4 != 0) reject("SCENE3D_GLB_STRIDE", p + "/byteStride");
        }
        view_bytes.push_back(length);
    }

    std::vector<std::uint64_t> accessor_lengths;
    for (std::size_t i = 0; i < root.at("accessors").size(); ++i) {
        const auto& accessor = root.at("accessors").at(i);
        const auto p = path + "/accessors/" + std::to_string(i);
        if (accessor.contains("sparse")) reject("SCENE3D_GLB_SPARSE_UNSUPPORTED", p + "/sparse");
        if (!accessor.contains("bufferView")) reject("SCENE3D_GLB_ACCESSOR_VIEW", p + "/bufferView");
        const auto view_index = decimal(accessor.at("bufferView"), p + "/bufferView");
        index(root.at("bufferViews"), static_cast<std::int64_t>(view_index), p + "/bufferView");
        const auto view = root.at("bufferViews").at(static_cast<std::size_t>(view_index));
        const auto count = decimal(accessor.at("count"), p + "/count");
        const auto component = decimal(accessor.at("componentType"), p + "/componentType");
        const auto type = accessor.at("type").get<std::string>();
        const auto width = components(type);
        const auto size = component_size(static_cast<int>(component));
        if (!width || !size) reject("SCENE3D_GLB_ACCESSOR_TYPE", p);
        const auto element = static_cast<std::uint64_t>(width) * static_cast<std::uint64_t>(size);
        if (count > UINT64_MAX / element) reject("SCENE3D_GLB_ACCESSOR_RANGE", p);
        const auto bytes_needed = count * element;
        const auto start = decimal(accessor.value("byteOffset", 0), p + "/byteOffset");
        if (start > view_bytes[view_index] || bytes_needed > view_bytes[view_index] - start)
            reject("SCENE3D_GLB_ACCESSOR_RANGE", p);
        if (count && view.contains("byteStride")) {
            const auto stride = decimal(view.at("byteStride"), p + "/bufferView/byteStride");
            if (stride < element || (count - 1) > (view_bytes[view_index] - start) / stride ||
                start + (count - 1) * stride + element > view_bytes[view_index])
                reject("SCENE3D_GLB_ACCESSOR_RANGE", p);
        }
        accessor_lengths.push_back(bytes_needed);
    }

    for (std::size_t i = 0; i < root.at("scenes").size(); ++i) {
        const auto& scene = root.at("scenes").at(i);
        if (scene.contains("nodes"))
            for (const auto& node : scene.at("nodes")) index(root.at("nodes"), node.get<std::int64_t>(), path + "/scenes/" + std::to_string(i) + "/nodes");
    }
    std::vector<int> node_states(root.at("nodes").size());
    std::function<void(std::int64_t)> visit_node = [&](std::int64_t node_index) {
        const auto& node = index(root.at("nodes"), node_index, path + "/nodes");
        const auto state = node_states[static_cast<std::size_t>(node_index)];
        if (state == 1) reject("SCENE3D_GLB_NODE_CYCLE", path + "/nodes/" + std::to_string(node_index));
        if (state == 2) return;
        node_states[static_cast<std::size_t>(node_index)] = 1;
        if (node.contains("children"))
            for (const auto& child : node.at("children")) visit_node(child.get<std::int64_t>());
        node_states[static_cast<std::size_t>(node_index)] = 2;
    };
    for (std::size_t i = 0; i < root.at("nodes").size(); ++i) visit_node(static_cast<std::int64_t>(i));

    std::uint64_t triangles = 0;
    for (std::size_t mesh_index = 0; mesh_index < root.at("meshes").size(); ++mesh_index) {
        const auto& mesh = root.at("meshes").at(mesh_index);
        const auto p = path + "/meshes/" + std::to_string(mesh_index);
        if (!mesh.contains("primitives") || mesh.at("primitives").empty()) reject("SCENE3D_GLB_PRIMITIVES", p + "/primitives");
        for (std::size_t primitive_index = 0; primitive_index < mesh.at("primitives").size(); ++primitive_index) {
            const auto& primitive = mesh.at("primitives").at(primitive_index);
            const auto pp = p + "/primitives/" + std::to_string(primitive_index);
            if (decimal(primitive.value("mode", 4), pp + "/mode") != 4) reject("SCENE3D_GLB_TRIANGLES_REQUIRED", pp + "/mode");
            if (primitive.contains("targets")) reject("SCENE3D_GLB_MORPH_UNSUPPORTED", pp + "/targets");
            const auto& attributes = primitive.at("attributes");
            const auto position_index = decimal(attributes.at("POSITION"), pp + "/attributes/POSITION");
            const auto& position = index(root.at("accessors"), static_cast<std::int64_t>(position_index), pp + "/attributes/POSITION");
            if (position.at("componentType") != 5126 || position.at("type") != "VEC3")
                reject("SCENE3D_GLB_POSITION_TYPE", pp + "/attributes/POSITION");
            const auto vertices = decimal(position.at("count"), pp + "/attributes/POSITION/count");
            std::uint64_t indices = vertices;
            if (primitive.contains("indices")) {
                const auto accessor_index = decimal(primitive.at("indices"), pp + "/indices");
                const auto& accessor = index(root.at("accessors"), static_cast<std::int64_t>(accessor_index), pp + "/indices");
                const auto component = decimal(accessor.at("componentType"), pp + "/indices/componentType");
                if ((component != 5121 && component != 5123 && component != 5125) || accessor.at("type") != "SCALAR")
                    reject("SCENE3D_GLB_INDEX_TYPE", pp + "/indices");
                indices = decimal(accessor.at("count"), pp + "/indices/count");
                const auto view_index = decimal(accessor.at("bufferView"), pp + "/indices/bufferView");
                const auto& view = root.at("bufferViews").at(static_cast<std::size_t>(view_index));
                const auto start = decimal(view.at("byteOffset"), pp + "/indices/bufferView/byteOffset") +
                                   decimal(accessor.value("byteOffset", 0), pp + "/indices/byteOffset");
                const auto stride = view.value("byteStride", static_cast<std::uint64_t>(component_size(static_cast<int>(component))));
                for (std::uint64_t item = 0; item < indices; ++item) {
                    const auto value = u64_from_accessor(bin, start + item * stride, static_cast<int>(component), pp + "/indices");
                    if (value >= vertices) reject("SCENE3D_GLB_INDEX_RANGE", pp + "/indices");
                }
            }
            if (indices % 3 != 0) reject("SCENE3D_GLB_TRIANGLE_COUNT", pp);
            if (indices > 600000 - triangles) reject("SCENE3D_GLB_TRIANGLE_BUDGET", pp);
            triangles += indices / 3;
            const auto position_view_index = decimal(position.at("bufferView"), pp + "/attributes/POSITION/bufferView");
            const auto& view = root.at("bufferViews").at(static_cast<std::size_t>(position_view_index));
            const auto start = decimal(view.at("byteOffset"), pp + "/attributes/POSITION/bufferView/byteOffset") +
                               decimal(position.value("byteOffset", 0), pp + "/attributes/POSITION/byteOffset");
            const auto stride = view.value("byteStride", 12);
            for (std::uint64_t vertex = 0; vertex < vertices; ++vertex)
                for (int axis = 0; axis < 3; ++axis) {
                    const auto value = f32(bin, start + vertex * stride + static_cast<std::uint64_t>(axis) * 4, pp + "/attributes/POSITION");
                    if (!std::isfinite(value)) reject("SCENE3D_GLB_POSITION_FINITE", pp + "/attributes/POSITION");
                }
        }
    }

    bool has_skin = root.contains("skins") && !root.at("skins").empty();
    if (has_skin) {
        for (std::size_t i = 0; i < root.at("skins").size(); ++i) {
            const auto& skin = root.at("skins").at(i);
            const auto p = path + "/skins/" + std::to_string(i);
            for (const auto& joint : skin.at("joints")) index(root.at("nodes"), joint.get<std::int64_t>(), p + "/joints");
            if (skin.contains("skeleton"))
                for (const auto& node : skin.at("skeleton")) index(root.at("nodes"), node.get<std::int64_t>(), p + "/skeleton");
            if (skin.contains("inverseBindMatrices"))
                index(root.at("accessors"), skin.at("inverseBindMatrices").get<std::int64_t>(), p + "/inverseBindMatrices");
        }
    }
    bool has_animation = root.contains("animations") && !root.at("animations").empty();
    if (has_animation) {
        if (root.at("animations").size() > 128) reject("SCENE3D_GLB_ANIMATION_BUDGET", path + "/animations");
        for (std::size_t i = 0; i < root.at("animations").size(); ++i) {
            const auto& animation = root.at("animations").at(i);
            const auto p = path + "/animations/" + std::to_string(i);
            if (!animation.contains("samplers") || !animation.contains("channels") ||
                animation.at("samplers").empty() || animation.at("channels").empty())
                reject("SCENE3D_GLB_ANIMATION_EMPTY", p);
            for (std::size_t s = 0; s < animation.at("samplers").size(); ++s) {
                const auto& sampler = animation.at("samplers").at(s);
                const auto sp = p + "/samplers/" + std::to_string(s);
                const auto input = decimal(sampler.at("input"), sp + "/input");
                const auto& times = index(root.at("accessors"), static_cast<std::int64_t>(input), sp + "/input");
                if (times.at("componentType") != 5126 || times.at("type") != "SCALAR" || decimal(times.at("count"), sp + "/input/count") < 2)
                    reject("SCENE3D_GLB_ANIMATION_TIME", sp + "/input");
                index(root.at("accessors"), sampler.at("output").get<std::int64_t>(), sp + "/output");
            }
            for (std::size_t c = 0; c < animation.at("channels").size(); ++c) {
                const auto& channel = animation.at("channels").at(c);
                const auto cp = p + "/channels/" + std::to_string(c);
                index(root.at("nodes"), channel.at("target").at("node").get<std::int64_t>(), cp + "/target/node");
                index(animation.at("samplers"), channel.at("sampler").get<std::int64_t>(), cp + "/sampler");
                const auto path_name = channel.at("target").at("path").get<std::string>();
                if (path_name != "translation" && path_name != "rotation" && path_name != "scale" && path_name != "weights")
                    reject("SCENE3D_GLB_ANIMATION_PATH", cp + "/target/path");
            }
        }
    }
    for (const Json& node : root.at("nodes")) {
        if (node.contains("mesh")) index(root.at("meshes"), node.at("mesh").get<std::int64_t>(), path + "/nodes/mesh");
        if (node.contains("skin") && !has_skin) reject("SCENE3D_GLB_SKIN_REFERENCE", path + "/nodes/skin");
    }

    GlbPreflight result;
    result.original_hash = hash(std::string_view(reinterpret_cast<const char*>(bytes.data()), bytes.size()));
    result.bytes = bytes.size();
    result.nodes = static_cast<std::uint32_t>(root.at("nodes").size());
    result.meshes = static_cast<std::uint32_t>(root.at("meshes").size());
    result.triangles = static_cast<std::uint32_t>(triangles);
    result.has_skin = has_skin;
    result.has_animation = has_animation;
    result.metadata = {{"assetVersion", "2.0"},
                       {"bufferBytes", buffer_bytes},
                       {"accessors", root.at("accessors").size()},
                       {"bufferViews", root.at("bufferViews").size()},
                       {"nodes", result.nodes}, {"meshes", result.meshes},
                       {"triangles", result.triangles},
                       {"skins", has_skin ? root.at("skins").size() : 0},
                       {"animations", has_animation ? root.at("animations").size() : 0},
                       {"textureCooker", "not_run_no_embedded_images"},
                       {"extensions", Json::array()}};
    result.metadata_hash = hash(result.metadata.dump());
    return result;
}
}


