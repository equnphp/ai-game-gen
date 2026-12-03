# 复用 GameGenCore 正常运行库，独立运行 Bundle 1.2 资源与精灵世界路径。
enable_testing()
add_executable(gg-sprite-world-tests "${CMAKE_CURRENT_LIST_DIR}/sprite_world.cpp")
target_compile_features(gg-sprite-world-tests PRIVATE cxx_std_20)
set_target_properties(gg-sprite-world-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-sprite-world-tests PRIVATE gg_runtime)
add_test(NAME sprite-world.world COMMAND gg-sprite-world-tests world)
add_test(NAME sprite-world.reject COMMAND gg-sprite-world-tests reject)
