// 验证纯几何及碰撞门控，库接缝与求解器行为由 Box2D 集成测试覆盖。
#include "engine/physics_geometry.hpp"
#include "core/schema/value.hpp"
#include <algorithm>
#include <cmath>
#include <iostream>
#include <numbers>

using gg::engine::Vec2;
using namespace gg::runtime::physics;
namespace {
void check(bool value,const char* message) {
    if(!value) throw std::runtime_error(message);
}
template<class F> void reject(F call,std::string_view code) {
    try{call();}
    catch(const gg::Error& error){check(error.code==code,"unexpected physics error");return;}
    throw std::runtime_error("invalid physics input accepted");
}
bool equal(Vec2 a,Vec2 b) {return a.x==b.x && a.y==b.y;}
bool same_pieces(const std::vector<GeometryPiece>& a,const std::vector<GeometryPiece>& b) {
    return std::ranges::equal(a,b,[](const GeometryPiece& x,const GeometryPiece& y){
        return x.kind==y.kind && equal(x.center,y.center) && x.radius==y.radius &&
            std::ranges::equal(x.vertices,y.vertices,equal);
    });
}
void primitives() {
    const auto box=bake_geometry({GeometryKind::box,{3,4},{2,4},NAN}, {-2,4},2);
    check(box.size()==1 && box[0].kind==GeometryKind::convex &&
        equal(box[0].vertices[0],{-4,4}) && equal(box[0].vertices[2],{-2,12}) &&
        gg::engine::signed_area(box[0].vertices)==16,"box center/size/mirror");
    const auto circle=bake_geometry({GeometryKind::circle,{3,4},{NAN,NAN},2}, {-2,2},2);
    check(circle.size()==1 && equal(circle[0].center,{-3,4}) && circle[0].radius==2,"circle units/mirror");
    reject([]{bake_geometry({GeometryKind::circle,{}, {},2},{1,2},1);},"PHYSICS_GEOMETRY_INVALID");
    reject([]{bake_geometry({GeometryKind::box,{}, {0.0009,1}},{1,1},1);},"PHYSICS_PROFILE_RANGE");
    reject([]{bake_geometry({GeometryKind::box,{}, {1001,1}},{1,1},1);},"PHYSICS_PROFILE_RANGE");
    check(bake_geometry({GeometryKind::box,{}, {0.001,1000}},{1,1},1).size()==1,"closed size interval");
}
void polygon() {
    const std::vector<Vec2> closed{{-1,0},{0,0},{1,0},{1,0},{1,1},{-1,1},{-1,0}};
    const auto clean=bake_geometry({GeometryKind::convex,{}, {},NAN,closed},{1,1},1);
    check(clean[0].vertices.size()==4 && closed.size()==7,"remove redundancies only in derived data");
    for(unsigned count:{8U,9U,64U}) {
        std::vector<Vec2> points;
        for(unsigned i=0;i<count;++i) {
            const auto a=2*std::numbers::pi*i/count;points.push_back({std::cos(a),std::sin(a)});
        }
        const auto baked=bake_geometry({GeometryKind::convex,{}, {},0,points},{-2,3},1);
        check(baked.size()==(count<=8?1:count-2),"fan count");
        std::vector<Vec2> mirrored;
        for(auto p:points) mirrored.push_back({-2*p.x,3*p.y});
        double area=0;
        for(const auto& piece:baked) {
            const auto part=gg::engine::signed_area(piece.vertices);
            check(part>0 && piece.vertices.size()<=8,"piece positive orientation");
            area+=part;
        }
        check(std::abs(area+gg::engine::signed_area(mirrored))<1e-12,"union area");
        std::reverse(points.begin(),points.end());
        std::rotate(points.begin(),points.begin()+3,points.end());
        const auto rotated=bake_geometry({GeometryKind::convex,{}, {},0,points},{-2,3},1);
        check(same_pieces(baked,rotated),"canonical fan invariant under source cyclic shift and reversal");
    }
    for(const auto& bad:std::vector<std::vector<Vec2>>{
        {{0,0},{2,2},{2,0},{0,2}},
        {{0,0},{2,0},{1,1},{2,2},{0,2}},
        {{0,0},{2,0},{1,0},{2,2},{0,2}},
        {{0,0},{0,2},{2,2},{0,2},{2,0}},
        {{0,0},{0,1},{INFINITY,2}}
    }) {
        reject([&]{bake_geometry({GeometryKind::convex,{}, {},0,bad},{1,1},1);},"PHYSICS_GEOMETRY_INVALID");
    }
}
void filter_and_height() {
    const std::pair<unsigned,unsigned> inputs[]={{0,31},{8,8}};
    const auto rules=CategoryRules::from_pairs(inputs);
    check(category_bit(31)==(1ULL<<31) && parse_mask("80000101")==0x80000101U,"32-bit mask");
    check(rules.mask(0,UINT32_MAX)==0x80000000U && rules.mask(31,UINT32_MAX)==1 &&
        rules.mask(8,UINT32_MAX)==0x100 && rules.mask(1,UINT32_MAX)==0,"symmetric allowed masks");
    check(CategoryRules::all().mask(31,0x444)==0x444 && CategoryRules::from_pairs({}).mask(31,UINT32_MAX)==0,
        "missing and explicitly empty differ");
    check(collision_masks_allow(0,0x80000000,31,1) && !collision_masks_allow(0,0x80000000,31,0),
        "bilateral mask");
    reject([]{category_bit(32);},"PHYSICS_CATEGORY_INVALID");
    reject([]{parse_mask("FFFFFFFF");},"PHYSICS_MASK_INVALID");
    const std::pair<unsigned,unsigned> repeated[]={{3,3},{3,3}};
    reject([&]{CategoryRules::from_pairs(repeated);},"PHYSICS_CATEGORY_PAIR_INVALID");
    const auto point=collider_height(5,-1,{2,2});
    check(point.min==6 && point.max==6 && height_intersects(point,{1,6}) &&
        !height_intersects(point,{1,5.999}),"closed vertical contact");
    reject([]{collider_height(0,0,{1,-1});},"PHYSICS_HEIGHT_INVALID");
    reject([]{collider_height(1e308,1e308,{0,0});},"PHYSICS_HEIGHT_INVALID");
}
}

int main() try {
    primitives();polygon();filter_and_height();
    std::cout<<"Physics geometry, deterministic fan, masks and height passed\n";
    return 0;
} catch(const std::exception& error) {
    std::cerr<<error.what()<<'\n';return 1;
}
