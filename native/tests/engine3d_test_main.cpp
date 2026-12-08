#include <iostream>
#include <stdexcept>
#include <string>
int run_scene_tests();
int run_glb_tests();
int run_runtime_tests();
int run_mesh_tests();
int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        const std::string suite(argv[1]);
        if (suite == "scene") return run_scene_tests();
        if (suite == "glb") return run_glb_tests();
        if (suite == "runtime") return run_runtime_tests();
        if (suite == "mesh") return run_mesh_tests();
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
    return 2;
}




