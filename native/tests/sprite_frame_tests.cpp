// 根据 RenderFrame 合同解码真实生产帧，坐标预期直接取冻结向量或手算公式。
#include "engine/resource.hpp"
#include "engine/sprite_frame.hpp"

#include <array>
#include <bit>
#include <cmath>
#include <cstdio>
#include <iostream>
#include <numbers>
#include <string_view>

namespace {
using gg::Json;
using gg::engine::Vec2;
using namespace gg::runtime;

constexpr auto world_id = "00000000-0000-4000-8000-00000000ff00";
constexpr auto camera_id = "00000000-0000-4000-8000-00000000ff01";
constexpr auto sprite_id = "00000000-0000-4000-8000-00000000ff02";
constexpr auto component_id = "00000000-0000-4000-8000-00000000ff03";
constexpr auto texture = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
constexpr std::array<Vec2, 4> fixed_corners{{{156, 86}, {164, 86}, {164, 94}, {156, 94}}};
constexpr std::array<Vec2, 4> whole_uv{{{0, 0}, {1, 0}, {1, 1}, {0, 1}}};
constexpr std::array<std::uint8_t, 4> tint{{0x12, 0x34, 0x80, 0xfe}};

void check(bool ok, std::string_view error) {
    if (!ok) throw std::runtime_error(std::string(error));
}

void near(double actual, double expected, std::string_view field) {
    if (!std::isfinite(actual) || std::abs(actual - expected) > 1e-5) {
        throw std::runtime_error(std::string(field) + " actual=" + std::to_string(actual)
                                 + " expected=" + std::to_string(expected));
    }
}

void near(Vec2 actual, Vec2 expected, std::string_view field) {
    near(actual.x, expected.x, field);
    near(actual.y, expected.y, field);
}

template <class Work>
void expect_error(Work run, std::string_view code = {}) {
    try {
        run();
    } catch (const gg::Error& error) {
        if (code.empty() || error.code == code) return;
        throw std::runtime_error("Unexpected runtime rejection: " + error.code);
    }
    throw std::runtime_error("Expected runtime rejection");
}

std::string test_id(unsigned value) {
    std::array<char, 37> out{};
    std::snprintf(out.data(), out.size(), "00000000-0000-4000-8000-%012x", value);
    return out.data();
}

EntityDefinition entity(const std::string& id, Vec2 at = {}) {
    EntityDefinition result;
    result.id = id;
    result.transform.position = at;
    return result;
}

SpriteDraw tile(std::string entity_id = sprite_id, std::string component = component_id) {
    return {.entity = std::move(entity_id), .component = std::move(component),
            .texture_index = 0, .size = {4, 4}, .anchor = {0.5, 0.5}, .uv = whole_uv, .tint = tint};
}

SpriteScene layout(std::vector<SpriteDraw> tiles = {tile()}) {
    return {.camera_entity = camera_id, .clear_color = "#000000ff", .viewport_width = 320,
            .viewport_height = 180, .zoom = 2, .textures = {texture}, .draws = std::move(tiles)};
}

SpriteFrame render(const SpriteScene& scene, const SceneWorld& world, double alpha = 1) {
    return render_sprite_frame(scene, world, alpha, 12, 9007199254740993ULL, 7);
}

struct Quad {
    std::array<Vec2, 4> corners, uv;
    std::array<std::uint8_t, 4> color;
    std::uint32_t texture, clip, order, flags;
};

std::uint32_t little(std::string_view bytes, std::size_t offset, std::size_t count) {
    std::uint32_t number = 0;
    for (std::size_t index = 0; index < count; ++index) {
        const auto octet = static_cast<unsigned char>(bytes.at(offset + index));
        number |= std::uint32_t{octet} << (8 * index);
    }
    return number;
}

Vec2 f32_pair(std::string_view bytes, std::size_t offset) {
    return {std::bit_cast<float>(little(bytes, offset, 4)), std::bit_cast<float>(little(bytes, offset + 4, 4))};
}

std::string frame_bytes(const SpriteFrame& frame, std::size_t count) {
    const auto& geometry = frame.payload.at("geometry");
    check(geometry.at("format") == "gg-quad80-le-1", "geometry format");
    check(geometry.at("quadCount") == count, "quad count");
    check(geometry.at("decodedBytes") == 80 * count, "decoded byte count");
    check(frame.sources.size() == count, "internal source map size");
    const auto bytes = decode_base64(geometry.at("base64").get_ref<const std::string&>(), 80 * count);
    check(bytes.size() == 80 * count, "base64 body size");
    check(geometry.at("sha256") == gg::hash(bytes), "geometry hash must cover exact raw quad bytes");
    return bytes;
}

Quad decode(std::string_view bytes, std::size_t at = 0) {
    bytes = bytes.substr(at * 80, 80);
    Quad result;
    result.texture = little(bytes, 0, 2);
    result.clip = little(bytes, 2, 2);
    result.order = little(bytes, 4, 4);
    result.flags = little(bytes, 76, 4);
    for (std::size_t index = 0; index < 4; ++index) {
        result.corners[index] = f32_pair(bytes, 8 + 16 * index);
        result.uv[index] = f32_pair(bytes, 16 + 16 * index);
        result.color[index] = static_cast<std::uint8_t>(little(bytes, 72 + index, 1));
    }
    return result;
}

void expect_quad(const Quad& quad, Vec2 displacement = {}) {
    for (std::size_t index = 0; index < 4; ++index) {
        near(quad.corners[index], fixed_corners[index] + displacement, "Quad80 position");
    }
}

void quad_vector() {
    SceneWorld world(world_id, {entity(camera_id), entity(sprite_id)});
    auto scene = layout();
    // 257 需要两个有效字节，以防只写了低八位或误用主机端序。
    scene.textures.clear();
    for (unsigned index = 0; index <= 257; ++index) scene.textures.push_back(gg::hash(test_id(index)));
    scene.draws.front().texture_index = 257;
    const auto frame = render(scene, world);
    const auto& wire = frame.payload;
    check(wire.size() == 11, "RenderFrame contains only public wire fields");
    check(wire.at("frameId") == "9007199254740993" && wire.at("tick") == "12"
              && wire.at("contextGeneration") == "7", "decimal counters must remain exact");
    check(wire.at("targetId") == "main" && wire.at("alpha") == 1 && wire.at("clearColor") == "#000000ff",
          "frame metadata");
    check(wire.at("logicalSize") == Json{{"width", 320}, {"height", 180}}, "logical camera viewport");
    check(wire.at("clips") == Json::array({{{"x", 0}, {"y", 0}, {"width", 320}, {"height", 180}}}),
          "viewport is clip zero");
    check(wire.at("textures") == scene.textures, "texture key order");
    check(frame.sources.at(0) == std::pair<std::string, std::string>{sprite_id, component_id}, "source identity");
    const auto quad = decode(frame_bytes(frame, 1));
    check(wire.at("geometry").at("sha256") ==
              "sha256:cbb12fe30a13fb2e66f9c63337a32b9f2dfc6797a6d39d9af2888e90624214d9", "fixed Quad80 byte vector");
    check(quad.texture == 257 && quad.clip == 0 && quad.order == 0 && quad.flags == 0, "Quad80 index/flag bytes");
    check(quad.color == tint, "straight tint bytes");
    expect_quad(quad);
    for (std::size_t corner = 0; corner < 4; ++corner) near(quad.uv[corner], whole_uv[corner], "source UV orientation");
}

void flip_vector() {
    const SceneWorld world(world_id, {entity(camera_id), entity(sprite_id)});
    auto scene = layout();
    for (const bool flip_x : {false, true}) {
        for (const bool flip_y : {false, true}) {
            scene.draws.front().flip_x = flip_x;
            scene.draws.front().flip_y = flip_y;
            const auto quad = decode(frame_bytes(render(scene, world), 1));
            expect_quad(quad);
            for (std::size_t corner = 0; corner < 4; ++corner) {
                auto expected = whole_uv[corner];
                if (flip_x) expected.x = 1 - expected.x;
                if (flip_y) expected.y = 1 - expected.y;
                near(quad.uv[corner], expected, "UV flipped once on requested axes");
            }
        }
    }
}

void sort_and_clip_vector() {
    std::vector<EntityDefinition> definitions{entity(camera_id)};
    std::vector<SpriteDraw> draws;
    auto add = [&](unsigned id, Vec2 position, int layer, int order, int schedule) {
        definitions.push_back(entity(test_id(id), position));
        auto draw = tile(test_id(id), test_id(id + 100));
        draw.layer = layer;
        draw.order = order;
        draw.schedule_ordinal = schedule;
        draws.push_back(std::move(draw));
    };

    // 不按合同次序提供绑定。下方先后分别验证 layer/order/schedule/component 四段键。
    add(7, {0, 0}, 1, -20, -1);
    add(6, {0, 0}, 0, 0, 7);
    add(4, {0, 0}, 0, 0, 3);
    add(2, {-80, 0}, 0, 0, 3);
    add(3, {0, 0}, 0, -1, 80);
    add(1, {0, 0}, -1, 90, 90);
    add(8, {-100, 0}, -9, 0, 0);
    add(9, {0, 100}, -9, 0, 0);
    // AABB 与左上角重叠，旋转后的细矩形落在 x+y<0 一侧，应完全剔除。
    add(10, {-81, -46}, -9, 0, 0);
    definitions.back().transform.rotation_radians = -std::numbers::pi / 4;
    draws.back().size = {8, 0.5};

    const SceneWorld world(world_id, std::move(definitions));
    const auto frame = render(layout(std::move(draws)), world);
    constexpr std::array<unsigned, 6> expected{{1, 3, 2, 4, 6, 7}};
    const auto bytes = frame_bytes(frame, expected.size());
    for (std::size_t index = 0; index < expected.size(); ++index) {
        const auto id = expected[index];
        check(frame.sources[index] == std::pair{test_id(id), test_id(id + 100)}, "stable quad/source order");
        const auto quad = decode(bytes, index);
        check(quad.order == index && quad.clip == 0, "ordinals contiguous after cull");
        expect_quad(quad, id == 2 ? Vec2{-160, 0} : Vec2{});
    }
}

void zero_area_vector() {
    SceneWorld world(world_id, {entity(camera_id), entity(sprite_id)});
    std::size_t remaining = SceneTransformEntry::tick_budget;
    {
        SceneTransformEntry edit(world, remaining);
        edit.set_local_scale(world.entity_reference(sprite_id), {-1, 1});
        edit.commit();
    }
    const auto scene = layout();
    (void)frame_bytes(render(scene, world, 0), 1);
    (void)frame_bytes(render(scene, world, 0.5), 0);
    (void)frame_bytes(render(scene, world, 1), 1);
    const auto mirrored = decode(frame_bytes(render(scene, world, 1), 1));
    near(mirrored.corners[0], {164, 86}, "negative scale keeps valid reversed quad");
}

void camera_vector() {
    auto camera = entity(camera_id);
    const auto sprite = entity(sprite_id);
    const auto scene = layout();
    for (const Vec2 invalid : {Vec2{1, 2}, Vec2{-1, 1}}) {
        camera.transform.scale = invalid;
        const SceneWorld world(world_id, {camera, sprite});
        expect_error([&] { (void)render(scene, world); }, "CAMERA_TRANSFORM_UNSUPPORTED");
    }
    auto parent = entity(test_id(21));
    parent.transform.scale = {2, 1};
    camera.parent_id = parent.id;
    camera.transform.scale = {1, 1};
    camera.transform.rotation_radians = std::numbers::pi / 4;
    const SceneWorld sheared(world_id, {camera, sprite, parent});
    expect_error([&] { (void)render(scene, sheared); }, "CAMERA_TRANSFORM_UNSUPPORTED");
    // 子相机世界矩阵恰好抵消非统一祖先，祖先本身仍不符合相机合同。
    camera.transform.rotation_radians = 0;
    camera.transform.scale = {0.5, 1};
    const SceneWorld cancelled_scale(world_id, {camera, sprite, parent});
    expect_error([&] { (void)render(scene, cancelled_scale); }, "CAMERA_TRANSFORM_UNSUPPORTED");

    const SceneWorld valid(world_id, {entity(camera_id), sprite});
    auto invalid_scene = scene;
    invalid_scene.zoom = 0;
    expect_error([&] { (void)render(invalid_scene, valid); }, "CAMERA_INVALID");
    invalid_scene.zoom = scene.zoom;
    invalid_scene.viewport_width = 16385;
    expect_error([&] { (void)render(invalid_scene, valid); }, "CAMERA_INVALID");
}

void committed_vector() {
    auto parent = entity(test_id(42));
    auto child = entity(sprite_id);
    child.parent_id = parent.id;
    SceneWorld published(world_id, {entity(camera_id), parent, child});
    auto candidate = published;
    candidate.begin_fixed_step();
    std::size_t remaining = SceneTransformEntry::tick_budget;
    const auto scene = layout();
    {
        SceneTransformEntry entry(candidate, remaining);
        entry.translate(candidate.entity_reference(parent.id), {1, 0});
        // 正在执行的候选世界与公开帧并存。查看公开帧不能读到瞬时写入。
        expect_quad(decode(frame_bytes(render(scene, published), 1)));
        entry.commit();
    }
    expect_quad(decode(frame_bytes(render(scene, published), 1)));
    published.swap(candidate);
    expect_quad(decode(frame_bytes(render(scene, published, 0), 1)));
    expect_quad(decode(frame_bytes(render(scene, published, 0.5), 1)), {1, 0});
    expect_quad(decode(frame_bytes(render(scene, published, 1), 1)), {2, 0});
    near(published.entity(sprite_id).world.point({0, 0}), {1, 0}, "interpolation leaves committed transform intact");

    // 同一实体的第二个精灵组件必须保持它自己的绑定颜色。
    const auto other_component = test_id(51);
    const auto sprites = layout({tile(sprite_id, component_id), tile(sprite_id, other_component)});
    const std::array<std::uint8_t, 4> animated{17, 34, 51, 255};
    {
        SceneTransformEntry entry(published, remaining);
        entry.set_tint(published.entity_reference(sprite_id), component_id, animated);
        entry.commit();
    }
    const auto frame = render(sprites, published);
    const auto bytes = frame_bytes(frame, 2);
    for (std::size_t i = 0; i < frame.sources.size(); ++i)
        check(decode(bytes, i).color == (frame.sources[i].second == component_id ? animated : tint),
              "animation tint only changes the bound sprite component");
}

void reproject_vector() {
    auto camera = entity(camera_id, {12, -7});
    camera.transform.rotation_radians = std::numbers::pi / 2;
    camera.transform.scale = {3, 3};
    auto sprite = entity(sprite_id, {15, -5});
    sprite.plane_height = 2;
    sprite.height_offset = 4;
    sprite.visual_offset = {3, 4};
    const SceneWorld world(world_id, {camera, sprite});
    const auto frame = render(layout(), world);
    const auto quad = decode(frame_bytes(frame, 1));
    near(quad.corners[0], {156, 82}, "rotation/height/visual offset before zoom");
    const auto& input = frame.payload.at("inputPlaneFromViewport");
    const gg::engine::Affine2D inverse{
        input.at("a").get<double>(), input.at("b").get<double>(), input.at("c").get<double>(),
        input.at("d").get<double>(), input.at("tx").get<double>(), input.at("ty").get<double>()};
    near(inverse.point({160, 90}), {12, -7}, "viewport center back-projects to camera position");
    near(inverse.point({164, 84}), {15, -5}, "height-zero reverse projection ignores sprite visual offsets");
}

void budget_vector() {
    constexpr std::size_t limit = 8192;
    const auto outside = test_id(10022);
    const SceneWorld world(world_id, {entity(camera_id), entity(sprite_id), entity(outside, {200, 0})});
    auto scene = layout({});
    scene.draws.reserve(limit + 2);
    for (std::size_t i = 0; i < limit; ++i) {
        scene.draws.push_back(tile(sprite_id, test_id(static_cast<unsigned>(i))));
    }
    scene.draws.push_back(tile(outside, test_id(10023)));
    const auto bytes = frame_bytes(render(scene, world), limit);
    check(decode(bytes, limit - 1).order == limit - 1, "exact limit retained with cull");
    scene.draws.push_back(tile(sprite_id, test_id(10024)));
    expect_error([&] { (void)render(scene, world); }, "RENDER_QUAD_LIMIT");
    auto too_many_textures = layout();
    too_many_textures.textures.resize(2049, texture);
    expect_error([&] { (void)render(too_many_textures, world); }, "RENDER_TEXTURE_LIMIT");
}
}

int main(int argc, const char* argv[]) {
    const std::array<std::pair<std::string_view, void (*)()>, 8> vectors{{
        {"QUAD80", quad_vector}, {"FLIP", flip_vector},
        {"SORT-CLIP", sort_and_clip_vector}, {"ZERO", zero_area_vector}, {"CAMERA", camera_vector},
        {"COMMITTED", committed_vector}, {"REPROJECT", reproject_vector}, {"BUDGET", budget_vector},
    }};
    try {
        check(argc == 2, "pass one named SpriteFrame vector");
        for (const auto& [name, run] : vectors) {
            if (name == argv[1]) {
                run();
                std::cout << name << " PASS\n";
                return 0;
            }
        }
        throw std::runtime_error("unknown SpriteFrame vector");
    } catch (const std::exception& error) {
        std::cerr << (argc > 1 ? argv[1] : "sprite-frame") << ": " << error.what() << '\n';
        return 1;
    }
}
