# 独立 GameGenCore 配置只挂本组渲染帧测试，运行库仍走正常构建。
enable_testing()
add_executable(gg-sprite-frame-tests "${CMAKE_CURRENT_LIST_DIR}/sprite_frame_tests.cpp")
target_compile_features(gg-sprite-frame-tests PRIVATE cxx_std_20)
set_target_properties(gg-sprite-frame-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-sprite-frame-tests PRIVATE gg_runtime)

foreach(vector QUAD80 FLIP SORT-CLIP ZERO CAMERA COMMITTED REPROJECT BUDGET)
  add_test(NAME "sprite-frame.${vector}" COMMAND gg-sprite-frame-tests "${vector}")
endforeach()
