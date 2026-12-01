// 在引用解析之后校验完整候选的地图几何、区块所有权及导航端点。
#include "core/document/map_model.hpp"
#include <charconv>
#include <cmath>
#include <limits>
#include <tuple>
#include <utility>

namespace gg::map_model {
namespace {
using Grid = std::pair<std::int64_t, std::int64_t>;
constexpr auto grid_min = std::numeric_limits<std::int32_t>::min();
constexpr auto grid_max = std::numeric_limits<std::int32_t>::max();

std::int64_t grid_integer(double value) {
    require(value >= grid_min && value <= grid_max && std::trunc(value) == value, "TYPE_MISMATCH");
    return static_cast<std::int64_t>(value);
}

Grid grid(const Json& vector) {
    return {grid_integer(vector.at("x").get<double>()), grid_integer(vector.at("y").get<double>())};
}

std::int64_t cell_axis(std::string_view value) {
    std::int32_t parsed = 0;
    const auto end = value.data() + value.size();
    const auto result = std::from_chars(value.data(), end, parsed);
    require(result.ec == std::errc{} && result.ptr == end, "TYPE_MISMATCH");
    return parsed;
}

Grid cell_position(std::string_view key) {
    const auto first = key.find(',');
    require(first != std::string_view::npos, "TYPE_MISMATCH");
    const auto second = key.find(',', first + 1);
    require(second != std::string_view::npos, "TYPE_MISMATCH");
    return {cell_axis(key.substr(0, first)), cell_axis(key.substr(first + 1, second - first - 1))};
}

std::int64_t floor_div(std::int64_t coordinate, std::int64_t size) {
    // C++ 整除向零截断，负坐标跨区块时须向下取整。
    return coordinate / size - (coordinate % size < 0);
}

struct Bounds {
    std::int64_t left, top, right, bottom;

    bool contains(Grid point) const {
        return left <= point.first && point.first < right && top <= point.second && point.second < bottom;
    }

    bool contains_offset(Grid point, const Json& offset) const {
        const auto x = static_cast<double>(point.first) + offset.at("x").get<double>();
        const auto y = static_cast<double>(point.second) + offset.at("y").get<double>();
        return left <= x && x < right && top <= y && y < bottom;
    }

    bool intersects(Grid chunk, std::int64_t size) const {
        const auto x = chunk.first * size;
        const auto y = chunk.second * size;
        return x < right && left < x + size && y < bottom && top < y + size;
    }
};

Bounds read_bounds(const Json& bounds) {
    const auto [x, y] = grid(bounds);
    const auto width = grid_integer(bounds.at("z").get<double>());
    const auto height = grid_integer(bounds.at("w").get<double>());
    // 右/下开界允许等于 INT32_MAX+1，只要求最后一个实际格在 32 位范围内。
    require(width > 0 && height > 0 && x + width - 1 <= grid_max && y + height - 1 <= grid_max,
            "TYPE_MISMATCH");
    return {x, y, x + width, y + height};
}

using Endpoint = std::tuple<std::int64_t, std::int64_t, double>;
struct Surface {
    std::string_view plane;
    bool ambiguous = false;
};
using Surfaces = std::map<Endpoint, Surface>;

Endpoint endpoint(const Json& value) {
    const auto [x, y] = grid(value);
    return {x, y, value.at("z").get<double>()};
}

void record_surface(Surfaces& surfaces, Grid position, double height, std::string_view plane) {
    const auto found = surfaces.find({position.first, position.second, height});
    if (found == surfaces.end()) return;
    auto& surface = found->second;
    if (surface.plane.empty()) surface.plane = plane;
    else if (surface.plane != plane) surface.ambiguous = true;
}

auto resolved_node(const Surfaces& surfaces, const Json& value) {
    const auto key = endpoint(value);
    const auto& surface = surfaces.at(key);
    require(!surface.plane.empty() && !surface.ambiguous, "INVALID_REFERENCE");
    // 同一平面的多图层合并，是否同一节点不取决于高度。
    return std::make_tuple(std::get<0>(key), std::get<1>(key), surface.plane);
}

void validate_placement(const Json& placement, const Bounds& bounds, Grid chunk, std::int64_t size) {
    const auto& position = placement.at("position");
    const Grid point{
        grid_integer(std::floor(position.at("x").get<double>())),
        grid_integer(std::floor(position.at("y").get<double>()))
    };
    require(bounds.contains(point) && Grid{floor_div(point.first, size), floor_div(point.second, size)} == chunk,
            "INVALID_REFERENCE");
    for (const auto* field : {"footprint", "entrances"}) {
        for (const auto& offset : placement.at(field)) {
            // 偏移可跨区块，累加后直接检查地图边界，避免缩窄超范围偏移。
            require(bounds.contains_offset(point, offset), "INVALID_REFERENCE");
        }
    }
}

void validate_chunk(const Json& chunk_body, const Json& map_body, const Bounds& bounds,
                    Grid chunk, std::int64_t size, Surfaces& surfaces) {
    const auto& layers = map_body.at("layers");
    const auto& planes = map_body.at("planes");
    for (const auto& [key, cell] : chunk_body.at("cells").items()) {
        const auto point = cell_position(key);
        require(bounds.contains(point) && Grid{floor_div(point.first, size), floor_div(point.second, size)} == chunk,
                "INVALID_REFERENCE");
        const auto& layer = layers.at(text(cell.at("layerId")));
        const auto& plane = layer.at("planeId").get_ref<const std::string&>();
        const auto height = planes.at(plane).at("baseHeight").get<double>() + cell.at("height").get<double>();
        require(std::isfinite(height), "TYPE_MISMATCH");
        if (!surfaces.empty() && cell.at("walkable").get<bool>()) record_surface(surfaces, point, height, plane);
    }
    for (const auto& placement : chunk_body.at("placements")) validate_placement(placement, bounds, chunk, size);
    for (const auto& region : chunk_body.at("regions")) {
        for (const auto& vertex : region.at("polygon")) {
            const auto x = vertex.at("x").get<double>();
            const auto y = vertex.at("y").get<double>();
            // 区域使用地图格坐标，其边界顶点允许与地图右/下开界重合。
            require(bounds.left <= x && x <= bounds.right && bounds.top <= y && y <= bounds.bottom,
                    "INVALID_REFERENCE");
        }
    }
}
}

void validate_state(const State& state) {
    std::set<std::string> listed_chunks;
    std::set<std::string> used_linked_navigation;
    for (const auto& [map_id, map] : state.documents) {
        if (map.kind != "map.definition") continue;
        const auto& body = map.body;
        const auto bounds = read_bounds(body.at("bounds"));
        const auto size = body.at("chunkSize").get<std::int64_t>();
        const auto nav_id = text(body.at("navigation").at("id"));
        const auto& links = state.documents.at(nav_id).body.at("links");
        Surfaces surfaces;
        if (!links.empty()) {
            require(used_linked_navigation.insert(nav_id).second, "INVALID_REFERENCE");
            // 仅索引导航实际请求的坐标和高度，避免每条 link 重扫所有格子。
            for (const auto& link : links) {
                surfaces.try_emplace(endpoint(link.at("from")));
                surfaces.try_emplace(endpoint(link.at("to")));
            }
        }

        std::set<Grid> coordinates;
        for (const auto& ref : body.at("chunks")) {
            const auto chunk_id = text(ref.at("id"));
            const auto& chunk = state.documents.at(chunk_id).body;
            require(chunk.at("map").at("id") == map_id && listed_chunks.insert(chunk_id).second,
                    "INVALID_REFERENCE");
            const auto position = grid(chunk.at("coord"));
            require(bounds.intersects(position, size) && coordinates.insert(position).second, "INVALID_REFERENCE");
            validate_chunk(chunk, body, bounds, position, size, surfaces);
        }

        for (const auto& link : links) {
            const auto from = resolved_node(surfaces, link.at("from"));
            const auto to = resolved_node(surfaces, link.at("to"));
            require(from != to, "INVALID_REFERENCE");
        }
    }
    // 地图声明覆盖每个存活区块；含链接的导航须且仅须归属一张地图。
    for (const auto& [id, document] : state.documents) {
        if (document.kind == "map.chunk") require(listed_chunks.contains(id), "INVALID_REFERENCE");
        if (document.kind == "map.navigation" && !document.body.at("links").empty())
            require(used_linked_navigation.contains(id), "INVALID_REFERENCE");
    }
}
}
