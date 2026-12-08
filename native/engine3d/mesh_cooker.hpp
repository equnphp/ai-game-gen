// GLB 原生网格派生物 cooker：从预检通过的 GLB 提取 triangle-list 几何数据。
// 合同 authoring-3d-native-viewport.1「本地资产」第 3 条：
// positions f32le×3、normals 可选 f32le×3、uv0 可选 f32le×2、indices u32le。
// 每个派生 block 声明 SHA-256、byteLength 和元素数。
#pragma once
#include "engine3d/scene3d.hpp"
#include <span>
#include <string>
#include <vector>
namespace gg::engine3d {

struct MeshBlock {
    std::vector<std::uint8_t> data;
    std::string sha256;
    std::uint64_t byte_length = 0;
    std::uint64_t element_count = 0;
};
struct CookedPrimitive {
    MeshBlock positions;
    std::optional<MeshBlock> normals;
    std::optional<MeshBlock> uv0;
    MeshBlock indices;
};
struct MeshCookedResult {
    std::vector<CookedPrimitive> primitives;
    std::uint32_t total_vertices = 0;
    std::uint32_t total_triangles = 0;
    // 规范摘要：所有 block 的 sha256 按序拼接后的 SHA-256。
    std::string content_hash;
};
// 先调 preflight_glb 确认结构安全，再提取几何数据并生成派生 block。
MeshCookedResult cook_mesh(std::span<const std::uint8_t> glb_bytes, const std::string& path = "#/mesh");
}
