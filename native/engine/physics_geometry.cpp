// 保留源形状的确定性边界。只有派生形状会去掉冗余顶点或拆分。
#include "engine/physics_geometry.hpp"
#include "core/schema/value.hpp"
#include <algorithm>
#include <cmath>
#include <limits>
#include <tuple>

namespace gg::runtime::physics {
namespace {
using engine::Vec2;
constexpr double min_size = 0.001;
constexpr double max_size = 1000;

void check_size(double value) {
    require(std::isfinite(value) && value >= min_size && value <= max_size, "PHYSICS_PROFILE_RANGE");
}

double positive_zero(double value) {
    return value == 0 ? 0 : value;
}

Vec2 bake_point(Vec2 point, Vec2 center, Vec2 scale, double units) {
    require(engine::finite(point), "PHYSICS_GEOMETRY_INVALID");
    const auto translated = point + center;
    const Vec2 baked{positive_zero(translated.x * scale.x / units),
                     positive_zero(translated.y * scale.y / units)};
    require(engine::finite(baked), "PHYSICS_PROFILE_RANGE");
    return baked;
}

bool same_point(Vec2 a, Vec2 b) { return a.x == b.x && a.y == b.y; }

int turn(Vec2 a, Vec2 b, Vec2 c) {
    const auto ab=b-a, ac=c-a;
    const double p=ab.x*ac.y, q=ab.y*ac.x, cross=p-q;
    // 误差只跟本次乘积量级相关，小而有效的米制形状不受固定面积门限影响。
    const double margin=8*std::numeric_limits<double>::epsilon()*(std::abs(p)+std::abs(q));
    return cross>margin ? 1 : cross< -margin ? -1 : 0;
}

void normalize_polygon(std::vector<Vec2>& points) {
    points.erase(std::unique(points.begin(),points.end(),same_point),points.end());
    if(points.size()>1 && same_point(points.front(),points.back())) points.pop_back();
    require(points.size()>=3,"PHYSICS_GEOMETRY_INVALID");
    for(std::size_t i=0;i<points.size();++i) {
        for(std::size_t j=i+1;j<points.size();++j)
            require(!same_point(points[i],points[j]),"PHYSICS_GEOMETRY_INVALID");
    }
    // 删除位于前后邻点之间的共线顶点；反向折返会重叠边，必须拒绝。
    for(std::size_t i=0;i<points.size();) {
        const auto prev=points[(i+points.size()-1)%points.size()];
        const auto current=points[i], next=points[(i+1)%points.size()];
        if(turn(prev,current,next)!=0) {++i;continue;}
        require(engine::dot(current-prev,current-next)<0 && points.size()>3,"PHYSICS_GEOMETRY_INVALID");
        points.erase(points.begin()+static_cast<std::ptrdiff_t>(i));
        i=0;
    }
    const auto winding=turn(points[0],points[1],points[2]);
    require(winding!=0,"PHYSICS_GEOMETRY_INVALID");
    // 单一局部转向不能排除星形自交。每条边必须支撑整个严格凸多边形。
    for(std::size_t i=0;i<points.size();++i) {
        const auto next=(i+1)%points.size();
        for(std::size_t j=0;j<points.size();++j) {
            if(j!=i && j!=next)
                require(turn(points[i],points[next],points[j])==winding,"PHYSICS_GEOMETRY_INVALID");
        }
    }
    // 引擎和 Box2D 均使用原数字坐标，镜像只改绕序，规范点按 (x,y) 排序选首。
    if(winding<0) std::reverse(points.begin(),points.end());
    const auto first=std::ranges::min_element(points,[](Vec2 a,Vec2 b){
        return std::tie(a.x,a.y)<std::tie(b.x,b.y);
    });
    std::rotate(points.begin(),first,points.end());
}

void check_extent(const std::vector<Vec2>& points) {
    const auto [left,right]=std::ranges::minmax_element(points,{},&Vec2::x);
    const auto [top,bottom]=std::ranges::minmax_element(points,{},&Vec2::y);
    check_size(right->x-left->x);
    check_size(bottom->y-top->y);
}

bool valid_height(HeightInterval range) {
    return std::isfinite(range.min) && std::isfinite(range.max) && range.min<=range.max;
}
}

std::vector<GeometryPiece> bake_geometry(const GeometryInput& source, Vec2 scale, double units) {
    require(engine::finite(scale) && scale.x!=0 && scale.y!=0 &&
        std::isfinite(units) && units>0 && units<=100000,"PHYSICS_PROFILE_RANGE");
    require(engine::finite(source.center),"PHYSICS_GEOMETRY_INVALID");
    if(source.kind==GeometryKind::circle) {
        const auto sx=std::abs(scale.x), sy=std::abs(scale.y);
        require(std::abs(sx-sy)<=1e-6*std::max(sx,sy),"PHYSICS_GEOMETRY_INVALID");
        require(std::isfinite(source.radius) && source.radius>0,"PHYSICS_GEOMETRY_INVALID");
        // 容差只消除等比例的浮点误差，取 X 轴尺度避免扩大圆。
        const auto radius=source.radius*sx/units;
        check_size(radius);
        return {{GeometryKind::circle,bake_point({},source.center,scale,units),radius,{}}};
    }
    std::vector<Vec2> vertices;
    if(source.kind==GeometryKind::box) {
        require(engine::finite(source.box_size) && source.box_size.x>0 && source.box_size.y>0,
            "PHYSICS_GEOMETRY_INVALID");
        const auto half=source.box_size*0.5;
        vertices={{-half.x,-half.y},{half.x,-half.y},{half.x,half.y},{-half.x,half.y}};
    } else {
        require(source.kind==GeometryKind::convex && source.vertices.size()>=3 && source.vertices.size()<=64,
            "PHYSICS_GEOMETRY_INVALID");
        vertices.assign(source.vertices.begin(),source.vertices.end());
    }
    for(auto& point:vertices) point=bake_point(point,source.center,scale,units);
    check_extent(vertices);
    normalize_polygon(vertices);
    if(vertices.size()<=8) return {{GeometryKind::convex,{},0,std::move(vertices)}};

    std::vector<GeometryPiece> pieces;
    pieces.reserve(vertices.size()-2);
    for(std::size_t i=1;i+1<vertices.size();++i)
        pieces.push_back({GeometryKind::convex,{},0,{vertices.front(),vertices[i],vertices[i+1]}});
    return pieces;
}

std::uint64_t category_bit(unsigned category) {
    require(category<32,"PHYSICS_CATEGORY_INVALID");
    return std::uint64_t{1}<<category;
}

std::uint32_t parse_mask(std::string_view hex) {
    require(hex.size()==8,"PHYSICS_MASK_INVALID");
    std::uint32_t result=0;
    for(char ch:hex) {
        require((ch>='0' && ch<='9') || (ch>='a' && ch<='f'),"PHYSICS_MASK_INVALID");
        result=(result<<4)|static_cast<std::uint32_t>(ch<='9'?ch-'0':ch-'a'+10);
    }
    return result;
}

CategoryRules CategoryRules::all() {
    CategoryRules rules;
    rules.allowed_.fill(UINT32_MAX);
    return rules;
}

CategoryRules CategoryRules::from_pairs(std::span<const std::pair<unsigned,unsigned>> pairs) {
    CategoryRules rules;
    for(const auto& [first,second]:pairs) {
        const auto a=static_cast<std::uint32_t>(category_bit(first));
        const auto b=static_cast<std::uint32_t>(category_bit(second));
        require(first<=second && (rules.allowed_[first]&b)==0,"PHYSICS_CATEGORY_PAIR_INVALID");
        rules.allowed_[first]|=b;
        rules.allowed_[second]|=a;
    }
    return rules;
}

std::uint32_t CategoryRules::mask(unsigned category, std::uint32_t collider_mask) const {
    (void)category_bit(category);
    return allowed_[category]&collider_mask;
}

bool collision_masks_allow(unsigned a, std::uint32_t mask_a, unsigned b, std::uint32_t mask_b) {
    const auto bit_a=category_bit(a), bit_b=category_bit(b);
    return (mask_a&bit_b)!=0 && (mask_b&bit_a)!=0;
}

HeightInterval collider_height(double plane, double offset, HeightInterval vertical) {
    require(std::isfinite(plane) && std::isfinite(offset) && valid_height(vertical),"PHYSICS_HEIGHT_INVALID");
    const auto base=plane+offset;
    HeightInterval result{base+vertical.min,base+vertical.max};
    require(valid_height(result),"PHYSICS_HEIGHT_INVALID");
    return result;
}

bool height_intersects(HeightInterval a, HeightInterval b) {
    return a.min<=b.max && b.min<=a.max;
}
}
