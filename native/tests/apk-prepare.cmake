# APK 主视口首片的固定快照预检回归：真实 Core 建工程并保留快照，再从只读快照预检与编译。
# 目标直接编入 Core 实现与预检源码；输出目录是构建树内的新目录。
if(TARGET gg_runtime)
  add_executable(gg-apk-prepare-tests
    "${CMAKE_CURRENT_LIST_DIR}/apk_prepare_tests.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../artifact/apk/prepare.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../artifact/h5/sprite_compile/sprite_compile.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/tasks/core.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/schema/request.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/session.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/migration.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/references.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/assets.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/proposal.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/catalog.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../platform/platform.cpp")
  target_include_directories(gg-apk-prepare-tests PRIVATE "${CMAKE_BINARY_DIR}/generated")
  target_compile_features(gg-apk-prepare-tests PRIVATE cxx_std_20)
  set_target_properties(gg-apk-prepare-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_compile_definitions(gg-apk-prepare-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-apk-prepare-tests PRIVATE gg_repository gg_runtime gg_compiler bcrypt)
  target_link_options(gg-apk-prepare-tests PRIVATE -static)
  add_test(NAME apk.prepare COMMAND gg-apk-prepare-tests "${CMAKE_BINARY_DIR}/apk-prepare-smoke")
endif()