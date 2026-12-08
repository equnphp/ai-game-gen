# 仅在独立基础自测配置中链接动画求值核心与运行链。
enable_testing()
add_executable(gg-animation-tests
  "${CMAKE_CURRENT_LIST_DIR}/animation_tests.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../engine/animation.cpp")
target_compile_features(gg-animation-tests PRIVATE cxx_std_20)
set_target_properties(gg-animation-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-animation-tests PRIVATE gg_runtime)
add_test(NAME animation.basic COMMAND gg-animation-tests)

# 运行链测试需要精灵动画开发档的安装绑定哈希；没有开启开发档时只登记求值核心。
if(GG_ENABLE_SPRITE_ANIM_DEV)
  add_executable(gg-animation-runner-tests "${CMAKE_CURRENT_LIST_DIR}/animation_runner_tests.cpp")
  target_compile_features(gg-animation-runner-tests PRIVATE cxx_std_20)
  set_target_properties(gg-animation-runner-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_link_libraries(gg-animation-runner-tests PRIVATE gg_runtime)
  add_test(NAME animation.runner COMMAND gg-animation-runner-tests)
endif()

if(GG_ENABLE_SPRITE_ANIM_DEV)
  add_test(NAME animation.dev-driver COMMAND gg-sprite-anim-dev-tests)
endif()
