// 自有固定夹具：几何、场景和标识均由本测试生成，不依赖外部模型。
#pragma once
#include "engine3d/runtime3d.hpp"
#include <cmath>
#include <cstring>
#include <stdexcept>
#include <string>
#include <vector>

namespace engine3d_test {
inline constexpr const char* ground = "10000000-0000-4000-8000-000000000001";
inline constexpr const char* ramp = "10000000-0000-4000-8000-000000000002";
inline constexpr const char* platform = "10000000-0000-4000-8000-000000000003";
inline constexpr const char* character = "10000000-0000-4000-8000-000000000004";
inline constexpr const char* key = "10000000-0000-4000-8000-000000000005";
inline constexpr const char* door = "10000000-0000-4000-8000-000000000006";
inline constexpr const char* checkpoint = "10000000-0000-4000-8000-000000000007";
inline constexpr const char* model = "10000000-0000-4000-8000-000000000008";
inline constexpr const char* resource = "10000000-0000-4000-8000-000000000009";
inline constexpr const char* key_id = "10000000-0000-4000-8000-00000000000a";

inline gg::Json transform(std::initializer_list<double> translation, std::initializer_list<double> rotation = {0, 0, 0, 1},
                          std::initializer_list<double> scale = {1, 1, 1}) {
    return {{"translation", translation}, {"rotation", rotation}, {"scale", scale}};
}
inline gg::Json object(const char* id, const char* kind, gg::Json value, gg::Json where = transform({0, 0, 0})) {
    value["id"] = id;
    value["name"] = id;
    value["kind"] = kind;
    value["transform"] = std::move(where);
    return value;
}
inline gg::Json author_scene(bool include_model = false) {
    gg::Json objects = gg::Json::array({
        object(ground, "static", {{"collider", {{"shape", "box"}, {"size", gg::Json::array({12, 1, 24})}}}}, transform({0, -0.5, 0})),
        object(ramp, "static", {{"collider", {{"shape", "ramp"}, {"size", gg::Json::array({2, 0.2, 6})}, {"rise", 1.35}}}}, transform({0, 0, 3})),
        object(platform, "static", {{"collider", {{"shape", "box"}, {"size", gg::Json::array({6, 1.2, 6})}}}}, transform({0, 0.6, 8.5})),
        object(character, "character", {{"character", {{"height", 1.4}, {"radius", 0.25}}}}, transform({0, 0.02, -2})),
        object(key, "key", {{"key", {{"keyId", key_id}}}, {"trigger", {{"size", gg::Json::array({1, 1.5, 1})}}}}, transform({2, 1.95, 5.5})),
        object(door, "door", {{"door", {{"keyId", key_id}}}, {"collider", {{"shape", "box"}, {"size", gg::Json::array({2, 2, 0.2})}}}}, transform({0, 2.2, 7})),
        object(checkpoint, "checkpoint", {{"checkpoint", {{"order", 1}}}, {"trigger", {{"size", gg::Json::array({2, 1.6, 2})}}}}, transform({0, 2, 8.5}))
    });
    if (include_model)
        objects.push_back(object(model, "model", {{"model", {{"resourceId", resource}}}}, transform({-2, 1.2, 1})));
    return {{"format", "gg-scene3d/1"}, {"name", "自有坡道钥匙门"}, {"tickRate", 60},
            {"gravity", gg::Json::array({0, -9.81, 0})}, {"moveSpeed", 2.0},
            {"resources", gg::Json::array()}, {"objects", objects}};
}
struct GlbFixture {
    gg::Json json;
    std::vector<std::uint8_t> bin;
};
inline std::uint32_t little(std::vector<std::uint8_t>& out, std::uint32_t value) {
    for (unsigned shift = 0; shift < 32; shift += 8) out.push_back(static_cast<std::uint8_t>(value >> shift));
    return 0;
}
inline GlbFixture cube_glb() {
    // 每面两个三角形，位置范围为 [-1,1]^3，索引与顶点都由本函数生成。
    const float positions[][3] = {
        {-1,-1,1},{1,-1,1},{1,1,1},{-1,1,1}, {-1,-1,-1},{-1,1,-1},{1,1,-1},{1,-1,-1},
        {-1,1,-1},{-1,1,1},{1,1,1},{1,1,-1}, {-1,-1,-1},{1,-1,-1},{1,-1,1},{-1,-1,1},
        {1,-1,-1},{1,1,-1},{1,1,1},{1,-1,1}, {-1,-1,-1},{-1,-1,1},{-1,1,1},{-1,1,-1}
    };
    const std::uint16_t indices[] = {0,1,2,0,2,3,4,5,6,4,6,7,8,9,10,8,10,11,
                                     12,13,14,12,14,15,16,17,18,16,18,19,20,21,22,20,22,23};
    GlbFixture result;
    for (const auto& position : positions) for (float value : position) {
        std::uint32_t bits;
        static_assert(sizeof(bits) == sizeof(value));
        std::memcpy(&bits, &value, sizeof(bits));
        little(result.bin, bits);
    }
    const auto index_offset = static_cast<std::uint32_t>(result.bin.size());
    for (auto index : indices) result.bin.push_back(static_cast<std::uint8_t>(index)), result.bin.push_back(static_cast<std::uint8_t>(index >> 8));
    while (result.bin.size() % 4) result.bin.push_back(0);
    result.json = {{"asset", {{"version", "2.0"}, {"generator", "GameGen self-owned cube"}}},
                   {"scene", 0}, {"scenes", gg::Json::array({{{"nodes", gg::Json::array({0})}}})},
                   {"nodes", gg::Json::array({{{"mesh", 0}}})},
                   {"meshes", gg::Json::array({{{"primitives", gg::Json::array({{{"attributes", {{"POSITION", 0}}},
                       {"indices", 1}, {"mode", 4}}})}}})},
                   {"accessors", gg::Json::array({
                       {{"bufferView", 0}, {"componentType", 5126}, {"count", 24}, {"type", "VEC3"},
                        {"min", gg::Json::array({-1, -1, -1})}, {"max", gg::Json::array({1, 1, 1})}},
                       {{"bufferView", 1}, {"componentType", 5123}, {"count", 36}, {"type", "SCALAR"}}})},
                   {"bufferViews", gg::Json::array({
                       {{"buffer", 0}, {"byteOffset", 0}, {"byteLength", index_offset}, {"target", 34962}},
                       {{"buffer", 0}, {"byteOffset", index_offset}, {"byteLength", 72}, {"target", 34963}}})},
                   {"buffers", gg::Json::array({{{"byteLength", result.bin.size()}}})}};
    return result;
}
inline std::vector<std::uint8_t> build_glb(const GlbFixture& fixture) {
    std::string json = fixture.json.dump();
    while (json.size() % 4) json.push_back(' ');
    std::vector<std::uint8_t> out;
    little(out, 0x46546c67); little(out, 2);
    little(out, static_cast<std::uint32_t>(12 + 8 + json.size() + 8 + fixture.bin.size()));
    little(out, static_cast<std::uint32_t>(json.size())); little(out, 0x4e4f534a);
    out.insert(out.end(), json.begin(), json.end());
    little(out, static_cast<std::uint32_t>(fixture.bin.size())); little(out, 0x004e4942);
    out.insert(out.end(), fixture.bin.begin(), fixture.bin.end());
    return out;
}
inline void add_resource(gg::Json& scene, gg::engine3d::MemoryResources& resources) {
    const auto bytes = build_glb(cube_glb());
    const std::string hash = gg::hash(std::string_view(reinterpret_cast<const char*>(bytes.data()), bytes.size()));
    scene["resources"] = gg::Json::array({{{"id", resource}, {"version", "1"}, {"mediaType", "model/gltf-binary"},
        {"sha256", hash}, {"bytes", bytes.size()}, {"license", {{"source", "GameGen generated fixture"}, {"rights", "Self-owned test asset"}}}}});
    gg::engine3d::ResourceBlob blob;
    blob.bytes = bytes;
    resources.add(resource, std::move(blob));
}
inline void check(bool condition, const std::string& message) {
    if (!condition) throw std::runtime_error(message);
}
inline void near(double actual, double expected, double tolerance, const std::string& message) {
    check(std::isfinite(actual) && std::abs(actual - expected) <= tolerance,
          message + " actual=" + std::to_string(actual) + " expected=" + std::to_string(expected));
}
}



