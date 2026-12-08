// GLB 原生网格派生物 cooker 实现。
// 复用 glb3d.cpp 的预检与二进制解析函数（同一编译单元可见）；
// 派生物格式：triangle-list, positions f32le×3, normals 可选 f32le×3,
// uv0 可选 f32le×2, indices u32le。每个 block 独立 SHA-256。
#include "engine3d/mesh_cooker.hpp"

#include <algorithm>
#include <cstring>
#include <functional>
namespace gg::engine3d {
namespace {
// GLB 二进制解析的内部辅助函数从 glb3d.cpp 匿名命名空间不可访问；
// 此处重新实现最小子集（u32/f32/u64 读取与 JSON 导航），与预检逻辑一致。
[[noreturn]] void reject(const char* code, const std::string& path) { throw SceneError(code, path); }
std::uint32_t read_u32(const std::uint8_t* p) {
    return static_cast<std::uint32_t>(p[0]) | (static_cast<std::uint32_t>(p[1]) << 8) |
           (static_cast<std::uint32_t>(p[2]) << 16) | (static_cast<std::uint32_t>(p[3]) << 24);
}
std::uint16_t read_u16(const std::uint8_t* p) {
    return static_cast<std::uint16_t>(p[0]) | (static_cast<std::uint16_t>(p[1]) << 8);
}
std::uint8_t read_u8(const std::uint8_t* p) { return p[0]; }
float read_f32(const std::uint8_t* p) {
    std::uint32_t bits = read_u32(p);
    float value;
    std::memcpy(&value, &bits, sizeof(value));
    return value;
}
std::uint64_t json_u64(const Json& v, const std::string& path) {
    if (!v.is_number()) reject("SCENE3D_GLB_ACCESSOR_TYPE", path);
    const auto n = v.get<double>();
    if (n < 0 || n != std::floor(n) || n > 1e15) reject("SCENE3D_GLB_ACCESSOR_RANGE", path);
    return static_cast<std::uint64_t>(n);
}
std::string json_str(const Json& v, const std::string& path) {
    if (!v.is_string()) reject("SCENE3D_GLB_ACCESSOR_TYPE", path);
    return v.get<std::string>();
}
int json_int(const Json& v, const std::string& path) {
    if (!v.is_number_integer()) reject("SCENE3D_GLB_ACCESSOR_TYPE", path);
    return v.get<int>();
}
const Json& jindex(const Json& arr, std::int64_t i, const std::string& path) {
    if (i < 0 || static_cast<std::size_t>(i) >= arr.size()) reject("SCENE3D_GLB_INDEX", path);
    return arr[static_cast<std::size_t>(i)];
}
MeshBlock make_block(const std::uint8_t* data, std::uint64_t byte_length, std::uint64_t element_count) {
    MeshBlock block;
    block.data.assign(data, data + byte_length);
    block.sha256 = hash(std::string_view(reinterpret_cast<const char*>(data), static_cast<std::size_t>(byte_length)));
    block.byte_length = byte_length;
    block.element_count = element_count;
    return block;
}
// 从 accessor 读取非交错 float 数据到 vector<float>。
std::vector<float> read_float_accessor(const std::uint8_t* bin, const Json& root,
                                       std::int64_t accessor_index, const std::string& path,
                                       std::uint64_t* out_count) {
    const auto& acc = jindex(root.at("accessors"), accessor_index, path);
    const auto p = path + "/accessors/" + std::to_string(accessor_index);
    if (json_int(acc.at("componentType"), p) != 5126) reject("SCENE3D_GLB_ACCESSOR_TYPE", p);
    const auto count = json_u64(acc.at("count"), p);
    const auto bv_idx = json_u64(acc.at("bufferView"), p);
    const auto& bv = jindex(root.at("bufferViews"), static_cast<std::int64_t>(bv_idx), p);
    const auto byte_offset = json_u64(acc.contains("byteOffset") ? acc.at("byteOffset") : Json(0), p);
    const auto start = json_u64(bv.contains("byteOffset") ? bv.at("byteOffset") : Json(0), p) + byte_offset;
    const auto stride = bv.contains("byteStride") ? json_u64(bv.at("byteStride"), p)
        : static_cast<std::uint64_t>(json_int(acc.at("componentType"), p) == 5126 ? 4 : 0);
    // 不处理 stride == 0 的情况
    const auto width = acc.at("type").get<std::string>() == "VEC3" ? 3
        : acc.at("type").get<std::string>() == "VEC2" ? 2 : 1;
    if (width == 0) reject("SCENE3D_GLB_ACCESSOR_TYPE", p);
    *out_count = count;
    std::vector<float> result(static_cast<std::size_t>(count) * static_cast<std::size_t>(width));
    for (std::uint64_t i = 0; i < count; ++i) {
        const auto base = start + i * stride;
        for (int c = 0; c < width; ++c) {
            const auto off = base + static_cast<std::uint64_t>(c) * 4;
            std::uint32_t bits = 0;
            std::memcpy(&bits, bin + off, 4);
            float value;
            std::memcpy(&value, &bits, sizeof(value));
            result[static_cast<std::size_t>(i) * width + c] = value;
        }
    }
    return result;
}
std::vector<std::uint32_t> read_indices(const std::uint8_t* bin, const Json& root,
                                        std::int64_t accessor_index, const std::string& path,
                                        std::uint64_t* out_count) {
    const auto& acc = jindex(root.at("accessors"), accessor_index, path);
    const auto p = path + "/accessors/" + std::to_string(accessor_index);
    const auto component = json_int(acc.at("componentType"), p);
    if (component != 5121 && component != 5123 && component != 5125)
        reject("SCENE3D_GLB_INDEX_TYPE", p);
    const auto count = json_u64(acc.at("count"), p);
    const auto bv_idx = json_u64(acc.at("bufferView"), p);
    const auto& bv = jindex(root.at("bufferViews"), static_cast<std::int64_t>(bv_idx), p);
    const auto byte_offset = json_u64(acc.contains("byteOffset") ? acc.at("byteOffset") : Json(0), p);
    const auto start = json_u64(bv.contains("byteOffset") ? bv.at("byteOffset") : Json(0), p) + byte_offset;
    const auto elem_size = component == 5121 ? 1 : component == 5123 ? 2 : 4;
    *out_count = count;
    std::vector<std::uint32_t> result(static_cast<std::size_t>(count));
    for (std::uint64_t i = 0; i < count; ++i) {
        const auto off = start + i * elem_size;
        if (component == 5121) result[static_cast<std::size_t>(i)] = read_u8(bin + off);
        else if (component == 5123) result[static_cast<std::size_t>(i)] = read_u16(bin + off);
        else result[static_cast<std::size_t>(i)] = read_u32(bin + off);
    }
    return result;
}
} // anon

MeshCookedResult cook_mesh(std::span<const std::uint8_t> glb_bytes, const std::string& path) {
    // 先调预检确认结构安全。
    const auto preflight = preflight_glb(glb_bytes, path);
    // 重新解析 GLB 获取 JSON root 和 BIN chunk。
    std::uint32_t magic = 0, version = 0, total_length = 0;
    std::memcpy(&magic, glb_bytes.data(), 4);
    std::memcpy(&version, glb_bytes.data() + 4, 4);
    std::memcpy(&total_length, glb_bytes.data() + 8, 4);
    std::size_t offset = 12;
    Json root;
    const std::uint8_t* bin_data = nullptr;
    std::uint64_t bin_size = 0;
    while (offset < glb_bytes.size()) {
        const auto chunk_len = read_u32(glb_bytes.data() + offset);
        const auto chunk_type = read_u32(glb_bytes.data() + offset + 4);
        offset += 8;
        const auto chunk = glb_bytes.subspan(offset, static_cast<std::size_t>(chunk_len));
        offset += chunk_len;
        if (chunk_type == 0x4e4f534a) {
            std::size_t end = chunk.size();
            while (end > 0 && chunk[end - 1] == ' ') --end;
            root = Json::parse(reinterpret_cast<const char*>(chunk.data()), reinterpret_cast<const char*>(chunk.data()) + end);
        } else if (chunk_type == 0x004e4942) {
            bin_data = chunk.data();
            bin_size = chunk.size();
        }
    }
    MeshCookedResult result;
    result.total_vertices = 0;
    result.total_triangles = 0;
    // 遍历所有 mesh primitives 提取几何数据。
    for (std::size_t mesh_idx = 0; mesh_idx < root.at("meshes").size(); ++mesh_idx) {
        const auto& mesh = jindex(root.at("meshes"), static_cast<std::int64_t>(mesh_idx), path + "/meshes");
        for (std::size_t prim_idx = 0; prim_idx < mesh.at("primitives").size(); ++prim_idx) {
            const auto& prim = jindex(mesh.at("primitives"), static_cast<std::int64_t>(prim_idx), path + "/meshes");
            const auto pp = path + "/meshes/" + std::to_string(mesh_idx) + "/primitives/" + std::to_string(prim_idx);
            CookedPrimitive cooked;
            const auto& attributes = prim.at("attributes");
            // POSITION
            {
                const auto pos_acc = json_u64(attributes.at("POSITION"), pp + "/POSITION");
                std::uint64_t vertex_count = 0;
                const auto floats = read_float_accessor(bin_data, root, static_cast<std::int64_t>(pos_acc), pp + "/POSITION", &vertex_count);
                // 验证有限值。
                for (auto v : floats)
                    if (!std::isfinite(v)) reject("SCENE3D_GLB_POSITION_FINITE", pp + "/POSITION");
                const auto byte_length = floats.size() * sizeof(float);
                cooked.positions = make_block(reinterpret_cast<const std::uint8_t*>(floats.data()), byte_length, vertex_count);
                result.total_vertices += static_cast<std::uint32_t>(vertex_count);
            }
            // NORMAL（可选）
            if (attributes.contains("NORMAL")) {
                const auto norm_acc = json_u64(attributes.at("NORMAL"), pp + "/NORMAL");
                std::uint64_t normal_count = 0;
                auto floats = read_float_accessor(bin_data, root, static_cast<std::int64_t>(norm_acc), pp + "/NORMAL", &normal_count);
                for (auto v : floats)
                    if (!std::isfinite(v)) reject("SCENE3D_GLB_NORMAL_FINITE", pp + "/NORMAL");
                const auto byte_length = floats.size() * sizeof(float);
                cooked.normals = make_block(reinterpret_cast<const std::uint8_t*>(floats.data()), byte_length, normal_count);
            }
            // TEXCOORD_0（可选）
            if (attributes.contains("TEXCOORD_0")) {
                const auto uv_acc = json_u64(attributes.at("TEXCOORD_0"), pp + "/TEXCOORD_0");
                std::uint64_t uv_count = 0;
                auto floats = read_float_accessor(bin_data, root, static_cast<std::int64_t>(uv_acc), pp + "/TEXCOORD_0", &uv_count);
                for (auto v : floats)
                    if (!std::isfinite(v)) reject("SCENE3D_GLB_UV_FINITE", pp + "/TEXCOORD_0");
                const auto byte_length = floats.size() * sizeof(float);
                cooked.uv0 = make_block(reinterpret_cast<const std::uint8_t*>(floats.data()), byte_length, uv_count);
            }
            // indices
            std::uint64_t index_count = 0;
            std::vector<std::uint32_t> indices;
            if (prim.contains("indices")) {
                const auto idx_acc = json_u64(prim.at("indices"), pp + "/indices");
                indices = read_indices(bin_data, root, static_cast<std::int64_t>(idx_acc), pp + "/indices", &index_count);
            } else {
                // 无索引时生成顺序索引。
                index_count = 0;
                // 从 POSITION accessor 获取顶点数。
                const auto pos_acc = json_u64(attributes.at("POSITION"), pp + "/POSITION");
                const auto& acc = jindex(root.at("accessors"), static_cast<std::int64_t>(pos_acc), pp);
                index_count = json_u64(acc.at("count"), pp + "/POSITION");
                indices.resize(static_cast<std::size_t>(index_count));
                for (std::uint64_t i = 0; i < index_count; ++i) indices[static_cast<std::size_t>(i)] = static_cast<std::uint32_t>(i);
            }
            // 验证 index < vertexCount（预检已拦，cooker 不重复）。
            for (auto idx : indices)
                if (idx >= cooked.positions.element_count)
                    reject("SCENE3D_GLB_INDEX_RANGE", pp + "/indices");
            if (index_count % 3 != 0) reject("SCENE3D_GLB_TRIANGLE_COUNT", pp);
            const auto idx_bytes = indices.size() * sizeof(std::uint32_t);
            cooked.indices = make_block(reinterpret_cast<const std::uint8_t*>(indices.data()), idx_bytes, index_count);
            result.total_triangles += static_cast<std::uint32_t>(index_count / 3);
            result.primitives.push_back(std::move(cooked));
        }
    }
    // 规范摘要：所有 block sha256 按序拼接。
    std::string all_hashes;
    for (const auto& prim : result.primitives) {
        all_hashes += prim.positions.sha256;
        if (prim.normals) all_hashes += prim.normals->sha256;
        if (prim.uv0) all_hashes += prim.uv0->sha256;
        all_hashes += prim.indices.sha256;
    }
    result.content_hash = hash(all_hashes);
    return result;
}
} // namespace gg::engine3d

