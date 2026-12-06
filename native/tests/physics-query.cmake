# 私有查询用例复用标量库和受控生产值边界，避免引入游戏或作者运行时。
enable_testing()
include("${CMAKE_CURRENT_LIST_DIR}/../cmake/Box2DScalar.cmake")
add_executable(gg-physics-query-tests
  "${CMAKE_CURRENT_LIST_DIR}/physics_query_tests.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../engine/physics_query.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../engine/physics_geometry.cpp")
target_compile_features(gg-physics-query-tests PRIVATE cxx_std_20)
set_target_properties(gg-physics-query-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-physics-query-tests PRIVATE gg_box2d_scalar gg_engine gg_values)
if(MINGW)
  target_link_options(gg-physics-query-tests PRIVATE -static)
endif()
add_test(NAME physics.query COMMAND gg-physics-query-tests)
