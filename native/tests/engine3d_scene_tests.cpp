#include "engine3d_fixture.hpp"
#include <iostream>
using gg::Json;
using gg::hash;
using namespace gg::engine3d;
using namespace engine3d_test;

namespace {
Json model_scene() {
    Json scene = author_scene(true);
    MemoryResources resources;
    add_resource(scene, resources);
    return scene;
}
void expect_error(const char* code, const std::function<void()>& work) {
    try { work(); }
    catch (const SceneError& error) {
        check(error.code == code, "expected " + std::string(code) + " actual " + error.code + " at " + error.path);
        return;
    }
    throw std::runtime_error("expected SceneError " + std::string(code));
}
}

int run_scene_tests() {
    std::cout << "scene schema bytes=" << scene_schema().dump().size() << '\n';
    const Json source = model_scene();
    const Json normalized = normalize_scene(source);
    check(normalized.at("objects").size() == 8, "model scene object count");
    check(normalized.at("objects")[0].at("id") == ground, "UUID sort order");
    check(normalized.dump() == normalize_scene(normalized).dump(), "normalization idempotent");

    Json reordered = source;
    std::reverse(reordered["objects"].begin(), reordered["objects"].end());
    check(normalize_scene(reordered).dump() == normalized.dump(), "input order independent");
    const auto worlds = world_transforms(normalized);
    check(near_equal(worlds.at(ramp).translation[2], 3), "ramp world translation");

    MemoryResources resources;
    Json with_resource = model_scene();
    // 解析器与声明使用同一自有夹具摘要。
    add_resource(with_resource, resources);
    const CompiledScene compiled = compile_scene(with_resource, resources);
    check(compiled.snapshot_hash == hash(compiled.preimage.dump()), "snapshot preimage hash");
    check(compiled.resources.size() == 1, "resource closure");
    const CompiledScene again = compile_scene(with_resource, resources);
    check(compiled.snapshot_hash == again.snapshot_hash, "snapshot deterministic");

    Json quaternion = model_scene();
    quaternion["objects"][3]["transform"]["rotation"] = Json::array({0, 0, 0, -1});
    const Json normalized_quaternion = normalize_scene(quaternion);
    check(normalized_quaternion.at("objects")[3].at("transform").at("rotation")[3] == 1, "quaternion sign canonical");

    Json cycle = model_scene();
    cycle["objects"][3]["parent"] = ground;
    cycle["objects"][0]["parent"] = character;
    expect_error("SCENE3D_PARENT_CYCLE", [&] { normalize_scene(cycle); });

    Json unknown = model_scene();
    unknown["objects"][0]["parent"] = "20000000-0000-4000-8000-000000000001";
    expect_error("SCENE3D_PARENT_UNKNOWN", [&] { normalize_scene(unknown); });

    Json duplicate = model_scene();
    duplicate["objects"][1]["id"] = character;
    expect_error("SCENE3D_DUPLICATE_OBJECT", [&] { normalize_scene(duplicate); });

    Json bad_scale = model_scene();
    bad_scale["objects"][3]["transform"]["scale"] = Json::array({0, 1, 1});
    expect_error("SCENE3D_SCHEMA", [&] { normalize_scene(bad_scale); });

    Json bad_quaternion = model_scene();
    bad_quaternion["objects"][3]["transform"]["rotation"] = Json::array({0, 0, 0, 0});
    expect_error("SCENE3D_QUATERNION_NORM", [&] { normalize_scene(bad_quaternion); });

    Json bad_trigger = model_scene();
    bad_trigger["objects"][4]["transform"]["rotation"] = {0, 0.3826834323650898, 0, 0.9238795325112867};
    expect_error("SCENE3D_TRIGGER_TRANSFORM", [&] { world_transforms(normalize_scene(bad_trigger)); });

    Json shear = model_scene();
    shear["objects"][7]["transform"]["scale"] = Json::array({2, 1, 1});
    shear["objects"][0]["parent"] = model;
    shear["objects"][0]["transform"]["rotation"] = Json::array({0, 0, 0.7071067811865476, 0.7071067811865476});
    expect_error("SCENE3D_TRANSFORM_SHEAR", [&] { world_transforms(normalize_scene(shear)); });

    Json bad_resource = model_scene();
    bad_resource["resources"][0]["sha256"] = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    expect_error("SCENE3D_RESOURCE_HASH", [&] { compile_scene(bad_resource, resources); });

    Json missing_resource = model_scene();
    missing_resource["objects"][7]["model"]["resourceId"] = "20000000-0000-4000-8000-000000000009";
    expect_error("SCENE3D_RESOURCE_REFERENCE", [&] { normalize_scene(missing_resource); });

    // 资源登记与对象放置分两步：已登记但暂未引用的资源合法，同一资源可被多个模型对象实例化。
    Json staged_resource = model_scene();
    staged_resource["objects"].erase(staged_resource["objects"].begin() + 7);
    check(normalize_scene(staged_resource).at("resources").size() == 1, "registered resource may be unreferenced");
    Json shared_resource = model_scene();
    Json instance = shared_resource["objects"][7];
    instance["id"] = "10000000-0000-4000-8000-00000000000c";
    instance["name"] = "model instance";
    shared_resource["objects"].push_back(instance);
    check(normalize_scene(shared_resource).at("objects").size() == 9, "resource shared by two model objects");
    check(compile_scene(shared_resource, resources).resources.size() == 1, "shared resource stays one closure entry");

    CompiledScene tampered = compiled;
    tampered.preimage["author"]["moveSpeed"] = 9;
    check(tampered.snapshot_hash != hash(tampered.preimage.dump()), "tamper changes preimage hash");
    std::cout << "scene tests passed\n";
    return 0;
}









