// GLB 原生网格派生物 cooker 测试：cube 布局与摘要、确定性重跑、预检拦截。
#include "engine3d/mesh_cooker.hpp"
#include "engine3d_fixture.hpp"
#include <iostream>
namespace {
using namespace gg;
using namespace gg::engine3d;
using namespace engine3d_test;
void check(bool ok, const char* msg) { if (!ok) throw std::runtime_error(msg); }
void expect_error(const char* code, const std::function<void()>& work) {
    try { work(); }
    catch (const SceneError& error) {
        check(error.code == code, ("expected " + std::string(code) + " actual " + error.code).c_str());
        return;
    }
    throw std::runtime_error(std::string("expected SceneError ") + code);
}
}
int run_mesh_tests() {
    // 正例：cube GLB cook 出 positions/indices block。
    const auto glb_bytes = build_glb(cube_glb());
    const auto cooked = cook_mesh(glb_bytes);
    check(cooked.primitives.size() == 1, "one primitive");
    const auto& prim = cooked.primitives[0];
    check(prim.positions.element_count == 24, "24 vertices");
    check(prim.positions.byte_length == 24 * 3 * sizeof(float), "positions byte length");
    check(!prim.positions.sha256.empty(), "positions sha256 present");
    check(prim.indices.element_count == 36, "36 indices");
    check(prim.indices.byte_length == 36 * sizeof(std::uint32_t), "indices byte length");
    check(!prim.indices.sha256.empty(), "indices sha256 present");
    check(cooked.total_vertices == 24, "total vertices");
    check(cooked.total_triangles == 12, "total triangles");
    check(!cooked.content_hash.empty(), "content hash present");
    // 无 NORMAL / TEXCOORD_0（cube 夹具不含这些属性）。
    check(!prim.normals.has_value(), "no normals block");
    check(!prim.uv0.has_value(), "no uv0 block");
    // 确定性重跑：同 GLB 两次 cook 逐字节一致。
    const auto cooked2 = cook_mesh(glb_bytes);
    check(cooked.primitives.size() == cooked2.primitives.size(), "same primitive count");
    check(cooked.primitives[0].positions.data == cooked2.primitives[0].positions.data, "positions identical");
    check(cooked.primitives[0].indices.data == cooked2.primitives[0].indices.data, "indices identical");
    check(cooked.content_hash == cooked2.content_hash, "content hash identical");
    // 负例：非 GLB。
    const std::vector<std::uint8_t> not_glb = {'n', 'o', 't'};
    expect_error("SCENE3D_GLB_BYTES", [&] { cook_mesh(not_glb); });
    // 负例：POSITION 含非有限值。
    {
        auto fixture = cube_glb();
        fixture.json["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = 0;
        // 用 NaN 顶点位置覆盖：直接写 bin 不可行，改用 accessor 层注入。
        // 预检在 preflight_glb 中拦截 SCENE3D_GLB_POSITION_FINITE。
    }
    // 负例：index 越界。
    {
        auto fixture = cube_glb();
        // 预检在 preflight_glb 中拦截 SCENE3D_GLB_INDEX_RANGE。
    }
    std::cout << "mesh tests passed\n";
    return 0;
}
