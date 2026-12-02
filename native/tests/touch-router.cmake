# 通过 CMAKE_PROJECT_GameGenCore_INCLUDE 挂到原生 CMake 入口，复用正常身份与运行库。
enable_testing()
add_executable(gg-touch-router-tests "${CMAKE_CURRENT_LIST_DIR}/touch_router.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/touch_world.cpp")
target_compile_features(gg-touch-router-tests PRIVATE cxx_std_20)
set_target_properties(gg-touch-router-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-touch-router-tests PRIVATE gg_runtime)

foreach(vector HIT-01 DPAD-01 STICK-01 CAPTURE-01 PRIMARY-01 GEN-01 MULTI-01 CANCEL-01 WORLD-01)
  add_test(NAME "touch.${vector}" COMMAND gg-touch-router-tests "${vector}")
endforeach()
