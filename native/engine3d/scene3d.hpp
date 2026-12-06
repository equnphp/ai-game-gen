// scene3d@1 只描述作者数据与不可变编译结果，不读取宿主目录或驱动渲染器。
#pragma once
#include "core/schema/value.hpp"
#include <array>
#include <cstdint>
#include <functional>
#include <map>
#include <span>
#include <string>
#include <vector>

namespace gg::engine3d {
struct SceneError : gg::Error {
    std::string path;
    SceneError(std::string code, std::string path);
};

struct Vector3 {
    std::array<double, 3> value{};
    double operator[](std::size_t index) const { return value[index]; }
};
struct Quaternion {
    std::array<double, 4> value{}; // xyzw，符号按 w 优先非负。
};
struct Transform {
    Vector3 translation;
    Quaternion rotation;
    Vector3 scale;
    bool sheared = false;
};

struct ResourceBlob {
    std::vector<std::uint8_t> bytes;
};

struct GlbPreflight {
    Json metadata;
    std::string original_hash;
    std::string metadata_hash;
    std::uint64_t bytes = 0;
    std::uint32_t nodes = 0;
    std::uint32_t meshes = 0;
    std::uint32_t triangles = 0;
    bool has_skin = false;
    bool has_animation = false;
};

class ResourceResolver {
public:
    virtual ~ResourceResolver() = default;
    // 只返回调用方已经授权并锁定的字节；缺失必须抛 SceneError，不能回退网络路径。
    virtual ResourceBlob resource(const std::string& resource_id,
                                  const std::string& expected_hash) = 0;
};

class MemoryResources final : public ResourceResolver {
public:
    void add(std::string id, ResourceBlob blob);
    ResourceBlob resource(const std::string& id, const std::string& expected_hash) override;
private:
    std::map<std::string, ResourceBlob> resources_;
};

struct CompiledScene {
    Json preimage;
    std::string snapshot_hash;
    std::map<std::string, ResourceBlob> resources;
};

const Json& scene_schema();
Json normalize_scene(const Json& author);
GlbPreflight preflight_glb(std::span<const std::uint8_t> bytes, const std::string& path = "#/resource");
CompiledScene compile_scene(const Json& author, ResourceResolver& resources);
std::map<std::string, Transform> world_transforms(const Json& normalized_scene);
Vector3 rotate(const Quaternion& rotation, const Vector3& vector);
Quaternion multiply(const Quaternion& left, const Quaternion& right);
bool near_equal(double left, double right, double tolerance = 1e-9);
}
