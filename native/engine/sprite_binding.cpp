// 核对场景、资产与渲染表的闭包，绑定完成前不交付任何局部结果。
#include "engine/sprite_binding.hpp"
#include <algorithm>
#include <cmath>
#include <tuple>

namespace gg::runtime {
namespace {
using Source = std::pair<std::string, std::string>;
using Index = std::map<std::string, const Json*>;
constexpr std::array<engine::Vec2, 4> whole_uv{{{0,0}, {1,0}, {1,1}, {0,1}}};

engine::Vec2 point(const Json& value) {
    return {value.at("x").get<double>(), value.at("y").get<double>()};
}

bool equals(engine::Vec2 a, engine::Vec2 b) {
    return a.x == b.x && a.y == b.y;
}

std::array<std::uint8_t, 4> rgba(const std::string& hex) {
    require(hex.size() == 9 && hex[0] == '#', "RENDER_COLOR_INVALID");
    const auto digit = [](char ch) {
        if (ch >= '0' && ch <= '9') return ch - '0';
        require(ch >= 'a' && ch <= 'f', "RENDER_COLOR_INVALID");
        return ch - 'a' + 10;
    };
    std::array<std::uint8_t, 4> color{};
    for (std::size_t i = 0; i < color.size(); ++i)
        color[i] = static_cast<std::uint8_t>(16 * digit(hex[2*i+1]) + digit(hex[2*i+2]));
    return color;
}

const Json& lookup(const Index& index, const Json& key, const char* error) {
    const auto found = index.find(text(key));
    require(found != index.end(), error);
    return *found->second;
}

void camera_transform(const Json& entities, std::string entity) {
    // 正向统一局部缩放沿父链封闭。逐级确认可定位无效祖先，即使后继局部缩放会抵消它。
    std::set<std::string> visited;
    std::vector<double> scales;
    for (;;) {
        require(visited.insert(entity).second && entities.contains(entity), "CAMERA_TRANSFORM_UNSUPPORTED");
        const auto& source = entities.at(entity);
        const auto& transform = source.at("transform");
        const auto scale = transform.at("scaleX").get<double>();
        require(std::isfinite(scale) && scale > 0 && scale == transform.at("scaleY").get<double>(),
            "CAMERA_TRANSFORM_UNSUPPORTED");
        scales.push_back(scale);
        if (source.at("parentId").is_null()) break;
        entity = text(source.at("parentId"));
    }
    double accumulated_scale = 1;
    for (auto scale = scales.rbegin(); scale != scales.rend(); ++scale) {
        accumulated_scale *= *scale;
        require(std::isfinite(accumulated_scale) && accumulated_scale > 0, "CAMERA_TRANSFORM_UNSUPPORTED");
    }
}

struct Texture {
    std::uint16_t index;
    std::string asset;
    engine::Vec2 natural_size;
    bool used = false;
};

Texture bind_texture(const Json& row, std::uint16_t index, double units,
    const Index& assets, const Index& blocks) {
    const auto& descriptor = row.at("descriptor");
    // 固定资产版本和原始 PNG 块分别闭合，RGBA8 派生块可由多份 descriptor 共享。
    const auto& asset_id = descriptor.at("sourceAssetId");
    const auto& asset = lookup(assets, asset_id, "RENDER_ASSET_MISSING");
    require(asset.at("assetVersionId") == descriptor.at("sourceAssetVersionId") &&
        asset.at("sourceBlobHash") == descriptor.at("sourceBlobHash") &&
        asset.at("sourceMetadataHash") == descriptor.at("sourceMetadataHash") &&
        asset.at("blockHash") == asset.at("sourceBlobHash"), "RENDER_ASSET_SOURCE_MISMATCH");
    const auto& source = lookup(blocks, asset.at("blockHash"), "RENDER_ASSET_BLOCK_MISSING");
    const auto source_bytes = decimal(asset.at("bytes"));
    require(asset.at("mediaType") == "image/png" && source.at("mediaType") == asset.at("mediaType") &&
        source.at("purpose") == "asset" && source.at("bytes") == asset.at("bytes") &&
        source_bytes > 0 && source_bytes <= 64ULL*1024*1024, "RENDER_ASSET_BLOCK_MISMATCH");

    const auto& levels = descriptor.at("levels");
    const auto& source_size = descriptor.at("sourceSize");
    const auto width = source_size.at("width").get<std::uint64_t>();
    const auto height = source_size.at("height").get<std::uint64_t>();
    const auto density = descriptor.at("pixelsPerMeter").get<double>();
    require(descriptor.at("descriptorVersion") == "gg-texture-rgba8-1" &&
        descriptor.at("colorSpace") == "srgb" && descriptor.at("alphaMode") == "straight" &&
        descriptor.at("filter") == "nearest" && descriptor.at("wrap") == "clamp" &&
        descriptor.at("mipmaps") == false && levels.size() == 1 &&
        width > 0 && width <= 2048 && height > 0 && height <= 2048 &&
        std::isfinite(density) && density >= 0.000001 && density <= 100000,
        "RENDER_TEXTURE_PROFILE_UNSUPPORTED");
    const auto& image = levels.at(0);
    require(image.at("level") == 0 && image.at("size") == source_size, "RENDER_TEXTURE_SIZE_MISMATCH");
    const auto& level_block = image.at("block");
    const auto& pixels = lookup(blocks, level_block.at("hash"), "RENDER_TEXTURE_BLOCK_MISSING");
    require(pixels.at("purpose") == "texture_pixels" && pixels.at("bytes") == level_block.at("bytes") &&
        decimal(pixels.at("bytes")) == width*height*4, "RENDER_TEXTURE_BLOCK_MISMATCH");
    require(row.at("textureKey") == hash(descriptor.dump()), "RENDER_TEXTURE_KEY_MISMATCH");

    // 与加工端同一 binary64 求值次序；保留完整图像尺寸和透明边。
    const engine::Vec2 size{static_cast<double>(width)*units/density, static_cast<double>(height)*units/density};
    require(engine::finite(size) && size.x > 0 && size.y > 0, "RENDER_TEXTURE_SIZE_MISMATCH");
    return {index, text(asset_id), size};
}

SpriteDraw bind_sprite(const Source& source, const Json& entity, const Json& row, const Texture& texture) {
    const auto& data = entity.at("components").at(source.second).at("data");
    const auto& asset = data.at("asset");
    require(asset.at("kind") == "asset" && asset.at("type") == "image" &&
        asset.at("scopeDocumentId").is_null() && asset.at("id") == texture.asset, "RENDER_SPRITE_ASSET_MISMATCH");
    require(data.at("frame").is_null() && data.at("anchorMode") == "component" &&
        data.at("renderMode") == "simple" && data.at("size").is_null(), "RENDER_SPRITE_MODE_UNSUPPORTED");
    const auto& border = row.at("borderUnits");
    require(row.at("renderMode") == "simple" && row.at("sizeUnits").is_null() &&
        equals(point(row.at("naturalSizeUnits")), texture.natural_size) &&
        equals(point(row.at("footpoint")), {0.5,1}) &&
        border.at("left") == 0 && border.at("top") == 0 &&
        border.at("right") == 0 && border.at("bottom") == 0, "RENDER_SPRITE_GEOMETRY_MISMATCH");
    for (std::size_t i = 0; i < whole_uv.size(); ++i)
        require(equals(point(row.at("uvCorners").at(i)), whole_uv[i]), "RENDER_SPRITE_UV_MISMATCH");

    const auto anchor = point(data.at("anchor"));
    require(engine::finite(anchor) && equals(point(row.at("anchor")), anchor) &&
        row.at("tint") == data.at("tint") && row.at("flipX") == data.at("flipX") &&
        row.at("flipY") == data.at("flipY") && row.at("layer") == data.at("layer") &&
        row.at("order") == data.at("order"), "RENDER_SPRITE_SOURCE_MISMATCH");
    // 保留源 UV 与翻转标志。真正的翻转仅在 C++ 构造 quad 时发生一次。
    return {source.first, source.second, texture.index, texture.natural_size, anchor, whole_uv,
        rgba(text(data.at("tint"))), data.at("flipX").get<bool>(), data.at("flipY").get<bool>(),
        data.at("layer").get<std::int32_t>(), data.at("order").get<std::int32_t>(),
        entity.at("scheduleOrdinal").get<std::int32_t>()};
}
}

SpriteScene bind_sprite_scene(const Json& bundle) {
    require(bundle.at("bundleFormat") == "gg-runtime-bundle-1.2", "BUNDLE_FORMAT_UNSUPPORTED");
    const auto& scene = bundle.at("scene");
    const auto& entities = scene.at("entities");
    const auto& render = bundle.at("render");
    require(scene.at("documentId") == bundle.at("entrySceneId"), "BUNDLE_SCENE_MISMATCH");
    require(render.at("profileId") == "gg-webgl1-quad80-1", "RENDER_PROFILE_UNSUPPORTED");
    SpriteScene layout;
    layout.clear_color = text(render.at("clearColor"));
    (void)rgba(layout.clear_color);
    std::set<std::string> component_ids;
    std::map<Source, const Json*> sprites;
    std::optional<Source> main;
    for (const auto& [entity_id, entity] : entities.items()) {
        for (const auto& [id, component] : entity.at("components").items()) {
            require(component.at("id") == id && component_ids.insert(id).second, "BUNDLE_COMPONENT_ID");
            if (component.at("enabled") == false) continue;
            const auto& type = component.at("type");
            if (type == "sprite2d") sprites.emplace(Source{entity_id,id}, &entity);
            if (type == "camera2d" && component.at("data").at("main") == true) {
                require(!main, "CAMERA_MAIN_AMBIGUOUS");
                main.emplace(entity_id,id);
            }
        }
    }
    require(main.has_value(), "CAMERA_MAIN_MISSING");
    const auto& active = scene.at("activeCamera");
    require(active.at("entityId") == main->first && active.at("componentId") == main->second, "CAMERA_ACTIVE_MISMATCH");
    const auto& camera = entities.at(main->first).at("components").at(main->second).at("data");
    require(camera.at("projection") == "orthographic" && camera.at("followEntity").is_null(), "CAMERA_MODE_UNSUPPORTED");
    camera_transform(entities, main->first);
    layout.camera_entity = main->first;
    layout.viewport_width = camera.at("viewport").at("width").get<std::uint32_t>();
    layout.viewport_height = camera.at("viewport").at("height").get<std::uint32_t>();
    layout.zoom = camera.at("zoom").get<double>();
    require(std::isfinite(layout.zoom) && layout.zoom > 0, "CAMERA_MODE_UNSUPPORTED");

    Index assets, blocks;
    for (const auto& asset : bundle.at("assets"))
        require(assets.emplace(text(asset.at("assetId")), &asset).second, "BUNDLE_DUPLICATE_ASSET");
    for (const auto& block : bundle.at("blocks"))
        require(blocks.emplace(text(block.at("hash")), &block).second, "BUNDLE_DUPLICATE_BLOCK");
    const auto units = bundle.at("unitsPerMeter").get<double>();
    require(std::isfinite(units) && units > 0, "RENDER_UNITS_INVALID");
    std::map<std::string, Texture> textures;
    std::map<std::string, std::string> cook_keys;
    std::set<std::string> textured_assets;
    std::uint64_t texture_bytes=0;
    for (const auto& row : render.at("textures")) {
        const auto key = text(row.at("textureKey"));
        const auto index = static_cast<std::uint16_t>(layout.textures.size()); // Schema 上限为 2048。
        auto texture = bind_texture(row, index, units, assets, blocks);
        // 同一像素块在不同纹理键下仍占独立 GPU 分配，按实际纹理累加。
        const auto bytes=decimal(row.at("descriptor").at("levels").at(0).at("block").at("bytes"));
        texture_bytes+=bytes;
        require(texture_bytes<=128ULL*1024*1024,"RENDER_TEXTURE_LIMIT");
        const auto [cooked, first] = cook_keys.emplace(text(row.at("descriptor").at("cookKey")), key);
        require(first || cooked->second == key, "COOK_NONDETERMINISTIC");
        require(textured_assets.insert(texture.asset).second &&
            textures.emplace(key, std::move(texture)).second, "RENDER_TEXTURE_SOURCE_CONFLICT");
        layout.textures.push_back(key);
    }

    for (const auto& row : render.at("bindings")) {
        const Source source{text(row.at("entityId")), text(row.at("componentId"))};
        const auto sprite = sprites.find(source);
        const auto texture = textures.find(text(row.at("textureKey")));
        require(sprite != sprites.end(), "RENDER_SPRITE_BINDING_CONFLICT");
        require(texture != textures.end(), "RENDER_TEXTURE_MISSING");
        layout.draws.push_back(bind_sprite(source, *sprite->second, row, texture->second));
        texture->second.used = true;
        sprites.erase(sprite);
    }
    require(sprites.empty(), "RENDER_SPRITE_BINDING_MISSING");
    require(std::ranges::all_of(textures, [](const auto& item) { return item.second.used; }),
        "RENDER_TEXTURE_UNBOUND");
    std::ranges::sort(layout.draws, [](const auto& a, const auto& b) {
        return std::tie(a.layer,a.order,a.schedule_ordinal,a.component) <
            std::tie(b.layer,b.order,b.schedule_ordinal,b.component);
    });
    return layout;
}
}
