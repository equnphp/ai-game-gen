// 物理首版的纯几何、类别与高度边界。输出形状使用米和 C++ 平面坐标。
#pragma once
#include "engine/math2d.hpp"
#include <array>
#include <cstdint>
#include <string_view>
#include <utility>

namespace gg::runtime::physics {
enum class GeometryKind { box, circle, convex };
struct GeometryInput {
    GeometryKind kind;
    engine::Vec2 center{}, box_size{};
    double radius{};
    std::span<const engine::Vec2> vertices{};
};
struct GeometryPiece {
    GeometryKind kind;
    engine::Vec2 center{};
    double radius{};
    std::vector<engine::Vec2> vertices;
};

// scale 已由调用方剥离刚体平移、旋转，保留局部镜像符号。
std::vector<GeometryPiece> bake_geometry(const GeometryInput& source, engine::Vec2 signed_scale,
    double units_per_meter);

std::uint64_t category_bit(unsigned category);
std::uint32_t parse_mask(std::string_view hex);
class CategoryRules {
    std::array<std::uint32_t,32> allowed_{};
public:
    static CategoryRules all();
    // 输入为规范 min:max 唯一对；提供空列表表示禁止所有组合。
    static CategoryRules from_pairs(std::span<const std::pair<unsigned,unsigned>> pairs);
    std::uint32_t mask(unsigned category, std::uint32_t collider_mask) const;
};
bool collision_masks_allow(unsigned a, std::uint32_t mask_a, unsigned b, std::uint32_t mask_b);

struct HeightInterval { double min{}, max{}; };
HeightInterval collider_height(double plane_height, double height_offset, HeightInterval vertical);
bool height_intersects(HeightInterval a, HeightInterval b);
}
