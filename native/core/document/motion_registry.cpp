// 身份按冻结输入的原字节核对。缺少任一登记时只关闭此扩展，不影响旧快照选读。
#include "core/document/motion_registry.hpp"
#include "core/document/animation_registry.hpp"
#include "core/document/motion_model.hpp"
#include "contracts.hpp"
#include <cmath>
#include <numbers>

namespace gg::motion_registry {
const Json& schema() {
    static const auto value = parse(motion_schema_json);
    return value;
}
const Json& registration() {
    static const auto value = parse(motion_registration_json);
    return value;
}
const std::optional<std::string>& bound_hash() {
    static const auto result = []() -> std::optional<std::string> {
        try {
            const auto& parent = animation_registry::bound_tint_registry_hash();
            const auto identity = hash(motion_registry_json);
            if (!parent || identity != "sha256:cd2acbb864af9922b349c081a319c0fe5a9bcabd33ea6ca8a52c570459dfff75")
                return std::nullopt;
            const auto preimage = parse(motion_registry_json);
            const auto& reg = registration();
            if (preimage.at("baseRegistryHash") != *parent ||
                preimage.at("bodySchemaHash") != hash(motion_schema_json) ||
                preimage.at("registrationHash") != hash(motion_registration_json) ||
                !schema().is_object()) return std::nullopt;
            for (auto key : {"baseRegistryHash", "bodySchemaHash", "semantics", "coreProtocol", "projectFormat"})
                if (preimage.at(key) != reg.at(key)) return std::nullopt;
            return identity;
        } catch (const std::exception&) {
            return std::nullopt;
        }
    }();
    return result;
}

Json describe() {
    const auto& identity = bound_hash();
    require(identity.has_value(), "UNSUPPORTED_SCHEMA");
    const auto& reg = registration();
    const auto& paths = reg.at("mutationPaths");
    // 可发现的是作者文档，编译与玩家档必须由相应组件另行证明。
    return {{"kind","motion.space"},{"schemaVersion",1},{"namespace","document"},{"status","implemented"},
            {"schemaJson",schema()},{"schemaHash",hash(schema().dump())},{"bodySchemaHash",reg.at("bodySchemaHash")},
            {"registryHash",*identity},{"baseRegistryHash",reg.at("baseRegistryHash")},
            {"mutablePaths",paths.at("set")},
            {"mutationPaths",{{"set_field",paths.at("set")},{"remove_field",paths.at("remove")}}},
            {"semanticRuleIds",{reg.at("semantics")}},{"referenceRules",reg.at("references")},
            {"componentTypes",Json::array()},{"runtimeProfiles",Json::array()},{"writerProfiles",Json::array()},
            {"limits",{{"bytes",1048576},{"operations",64}}}};
}

namespace {
struct Bounds {
    std::int64_t left, top, right, bottom;

    void check(const Json& item, bool point) const {
        const auto x = item.at("xMm").get<std::int64_t>();
        const auto z = item.at("zMm").get<std::int64_t>();
        require(x >= left && x < right && z >= top && z < bottom, "INVALID_MESSAGE");
        if (point) return;
        double dx, dz;
        if (item.at("kind") == "circle") {
            dx = dz = item.at("radiusMm").get<double>();
        } else {
            const double w = item.at("widthMm").get<double>() / 2;
            const double d = item.at("depthMm").get<double>() / 2;
            // 投影半径按半圈重复。正交角单独处理，允许盒外缘精确贴边。
            const auto yaw = std::abs(item.at("yawMilliDeg").get<int>() % 180000);
            const double angle = yaw * std::numbers::pi / 180000.;
            const auto c = yaw == 90000 ? 0. : std::abs(std::cos(angle));
            const auto s = yaw == 90000 ? 1. : std::sin(angle);
            dx = c * w + s * d;
            dz = s * w + c * d;
        }
        require(dx <= x - left && dx <= right - x && dz <= z - top && dz <= bottom - z, "INVALID_MESSAGE");
    }
};
}

void validate_links(const State& state) {
    // 先由全局引用索引确认类型和作用域，再检查两个合法 ID 确实属于同一通行面。
    // 关卡可达性及开发玩家的投影限制在编译阶段判定，作者可以保存未完工的关卡。
    for (const auto& [id,doc] : state.documents) {
        if (!motion_model::supports(doc)) continue;
        std::map<std::string, Bounds> bounds;
        const auto cell = doc.body.at("cellMm").get<std::int64_t>();
        for (const auto& [zone_id,zone] : doc.body.at("zones").items()) {
            const auto& map = state.documents.at(text(zone.at("map").at("id"))).body;
            const auto& layer = map.at("layers").at(text(zone.at("layerId")));
            require(layer.at("planeId") == zone.at("planeId"), "INVALID_REFERENCE");
            const auto& rect = map.at("bounds");
            const auto left = rect.at("x").get<std::int64_t>() * cell;
            const auto top = rect.at("y").get<std::int64_t>() * cell;
            bounds.emplace(zone_id, Bounds{left, top, left + rect.at("z").get<std::int64_t>() * cell,
                                                      top + rect.at("w").get<std::int64_t>() * cell});
        }
        for (const auto& anchor : doc.body.at("anchors")) bounds.at(text(anchor.at("zoneId"))).check(anchor, true);
        for (const auto& shape : doc.body.at("shapes")) bounds.at(text(shape.at("zoneId"))).check(shape, false);
    }
}
}
