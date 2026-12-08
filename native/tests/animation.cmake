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

# 动画作者路径通过真实 Core 事务验证，使用隔离的临时工程目录。
add_executable(gg-animation-authoring-tests
  "${CMAKE_CURRENT_LIST_DIR}/animation_authoring_tests.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../artifact/animation/sprite_sources.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/tasks/core.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/schema/request.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/application/session.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/application/migration.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/application/references.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/assets/assets.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/assets/proposal.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../core/assets/catalog.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../platform/platform.cpp")
target_include_directories(gg-animation-authoring-tests PRIVATE "${CMAKE_BINARY_DIR}/generated")
target_compile_features(gg-animation-authoring-tests PRIVATE cxx_std_20)
set_target_properties(gg-animation-authoring-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-animation-authoring-tests PRIVATE gg_repository gg_runtime)
if(WIN32)
  target_compile_definitions(gg-animation-authoring-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-animation-authoring-tests PRIVATE bcrypt)
  target_link_options(gg-animation-authoring-tests PRIVATE -static)
endif()
add_dependencies(gg-animation-tests gg-animation-authoring-tests)
add_test(NAME animation.authoring COMMAND gg-animation-authoring-tests "${CMAKE_BINARY_DIR}/animation-authoring-smoke")

# 指定构建动画测试目标时，一并准备 CTest 所需的开发档程序。
if(GG_ENABLE_SPRITE_ANIM_DEV)
  add_dependencies(gg-animation-tests gg-animation-runner-tests gg-sprite-anim-dev gg-sprite-anim-dev-tests)
endif()
