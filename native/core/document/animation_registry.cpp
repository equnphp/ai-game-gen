// 注册只读取随构建嵌入的冻结机器文件；实际轨道表或身份不符时保持不可用。
#include "core/document/animation_registry.hpp"
#include "contracts.hpp"
namespace gg::animation_registry {

const Json& author_schema() {
    static const Json value = parse(animation_author_schema_json);
    return value;
}

const Json& registration() {
    static const Json value = parse(animation_author_registration_json);
    return value;
}

const std::optional<std::string>& bound_registry_hash() {
    static const std::optional<std::string> result = []() -> std::optional<std::string> {
        try {
            const auto preimage = parse(animation_author_registry_json);
            const auto& reg = registration();
            const auto& schema = author_schema();
            // 外层预像与作者 Schema 按原始字节取摘要；注册和轨道表按规范 JSON 取摘要。
            if (hash(animation_author_registry_json) != schema_catalog_hash ||
                hash(animation_author_schema_json) != text(preimage.at("authorSchemaHash")) ||
                hash(reg.dump()) != registration_hash ||
                registration_hash != text(preimage.at("registrationHash")) ||
                hash(parse(animation_tracks_json).dump()) != text(preimage.at("trackRegistryHash")) ||
                reg.at("trackRegistryHash") != preimage.at("trackRegistryHash") ||
                reg.at("baseRegistryHash") != preimage.at("baseRegistryHash") ||
                reg.at("compileCatalogHash") != preimage.at("compileCatalogHash") ||
                reg.at("semantics") != preimage.at("semantics") ||
                schema.at("$defs").at("clip").at("x-family") != "ANIM" ||
                schema.at("$defs").at("player").contains("x-family"))
                return std::nullopt;
            return std::string(schema_catalog_hash);
        } catch (const std::exception&) {
            return std::nullopt;
        }
    }();
    return result;
}

const std::optional<std::string>& bound_tint_registry_hash() {
    static const std::optional<std::string> result = []() -> std::optional<std::string> {
        try {
            const auto& parent = bound_registry_hash();
            if (!parent) return std::nullopt;
            const auto preimage = parse(animation_tint_registry_json);
            const auto reg = parse(animation_tint_registration_json);
            const auto& parent_registration = registration();
            // 子注册沿用已核过的作者 Schema 与轨道身份，并精确绑定双精灵规则原件。
            if (hash(animation_tint_registry_json) != tint_catalog_hash ||
                hash(reg.dump()) != tint_registration_hash ||
                text(preimage.at("registrationHash")) != tint_registration_hash ||
                text(preimage.at("authorSchemaHash")) != hash(animation_author_schema_json) ||
                text(preimage.at("baseRegistryHash")) != *parent) return std::nullopt;
            for (const auto* field : {"baseRegistryHash", "inheritedPublicRegistryHash",
                                     "compileCatalogHash", "trackRegistryHash", "semantics"})
                if (reg.at(field) != preimage.at(field)) return std::nullopt;
            if (reg.at("trackRegistryHash") != parent_registration.at("trackRegistryHash") ||
                reg.at("compileCatalogHash") != parent_registration.at("compileCatalogHash") ||
                reg.at("inheritedPublicRegistryHash") != parent_registration.at("baseRegistryHash"))
                return std::nullopt;
            return std::string(tint_catalog_hash);
        } catch (const std::exception&) {
            return std::nullopt;
        }
    }();
    return result;
}
} // namespace gg::animation_registry
