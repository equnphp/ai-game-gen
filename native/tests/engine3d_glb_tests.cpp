#include "engine3d_fixture.hpp"
#include <cstring>
#include <iostream>
using gg::Json;
using gg::hash;
using namespace gg::engine3d;
using namespace engine3d_test;

namespace {
void expect_error(const char* code, const std::function<void()>& work) {
    try { work(); }
    catch (const SceneError& error) {
        check(error.code == code, "expected " + std::string(code) + " actual " + error.code + " at " + error.path);
        return;
    }
    throw std::runtime_error("expected SceneError " + std::string(code));
}
}

int run_glb_tests() {
    const GlbFixture fixture = cube_glb();
    const auto bytes = build_glb(fixture);
    const GlbPreflight result = preflight_glb(bytes);
    check(result.meshes == 1 && result.nodes == 1 && result.triangles == 12, "cube counts");
    check(!result.has_skin && !result.has_animation, "static fixture flags");
    check(result.original_hash == hash(std::string_view(reinterpret_cast<const char*>(bytes.data()), bytes.size())), "GLB original hash");
    check(result.metadata_hash == preflight_glb(build_glb(cube_glb())).metadata_hash, "GLB metadata deterministic");

    auto broken = bytes;
    broken[8] = 1;
    expect_error("SCENE3D_GLB_LENGTH", [&] { preflight_glb(broken); });

    GlbFixture external = cube_glb();
    external.json["buffers"][0]["uri"] = "relative.bin";
    expect_error("SCENE3D_GLB_EXTERNAL_URI", [&] { preflight_glb(build_glb(external)); });

    GlbFixture extension = cube_glb();
    extension.json["extensionsRequired"] = Json::array({"KHR_texture_transform"});
    expect_error("SCENE3D_GLB_EXTENSION_REQUIRED", [&] { preflight_glb(build_glb(extension)); });

    // 使用直接偏移写入一个超范围索引，避免依赖 JSON 的填充长度。
    const auto json_padded = (fixture.json.dump().size() + 3) / 4 * 4;
    auto bad_index = bytes;
    bad_index[12 + 8 + json_padded + 8 + fixture.bin.size() - 72] = 0xff;
    expect_error("SCENE3D_GLB_INDEX_RANGE", [&] { preflight_glb(bad_index); });

    auto bad_float = bytes;
    const std::uint32_t nan_bits = 0x7fc00000;
    std::memcpy(bad_float.data() + 12 + 8 + json_padded + 8, &nan_bits, sizeof(nan_bits));
    expect_error("SCENE3D_GLB_POSITION_FINITE", [&] { preflight_glb(bad_float); });

    GlbFixture cycle = cube_glb();
    cycle.json["nodes"][0]["children"] = Json::array({0});
    expect_error("SCENE3D_GLB_NODE_CYCLE", [&] { preflight_glb(build_glb(cycle)); });

    GlbFixture range = cube_glb();
    range.json["bufferViews"][0]["byteLength"] = 999999;
    expect_error("SCENE3D_GLB_VIEW_RANGE", [&] { preflight_glb(build_glb(range)); });

    GlbFixture padding = cube_glb();
    padding.json["buffers"][0]["byteLength"] = padding.bin.size() - 1;
    padding.bin.back() = 1;
    expect_error("SCENE3D_GLB_BIN_PADDING", [&] { preflight_glb(build_glb(padding)); });
    std::cout << "GLB tests passed\n";
    return 0;
}








