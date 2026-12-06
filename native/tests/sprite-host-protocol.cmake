# 通过 CMAKE_PROJECT_GameGenCore_INCLUDE 挂到原生 CMake 入口，与既有 tests 同法接入；
# 只新增本测试目标，复用正常 gg_runtime（SpriteHost 实现随运行库编入），不重复编译生产源码。
enable_testing()
add_executable(gg-sprite-host-tests "${CMAKE_CURRENT_LIST_DIR}/sprite_host_protocol.cpp")
target_compile_features(gg-sprite-host-tests PRIVATE cxx_std_20)
set_target_properties(gg-sprite-host-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-sprite-host-tests PRIVATE gg_runtime)

foreach(vector HANDSHAKE IDENTITY RENDERER RELEASE)
  add_test(NAME "sprite-host.${vector}" COMMAND gg-sprite-host-tests "${vector}")
endforeach()
