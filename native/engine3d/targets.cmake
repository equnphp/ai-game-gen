# 在主工程 gg_values 定义后接入；默认只编译无物理作者模型，不下载或改写宿主。

file(READ "${GG_ENGINE3D_ROOT}/scene3d.schema.json" GG_SCENE3D_SCHEMA)
configure_file("${GG_ENGINE3D_ROOT}/scene3d.schema.hpp.in" "${CMAKE_CURRENT_BINARY_DIR}/generated/engine3d/scene3d.schema.hpp" @ONLY)
file(READ "${GG_ENGINE3D_ROOT}/playtest-replay.schema.json" GG_PLAYTEST_REPLAY_SCHEMA)
configure_file("${GG_ENGINE3D_ROOT}/playtest-replay.schema.hpp.in" "${CMAKE_CURRENT_BINARY_DIR}/generated/engine3d/playtest-replay.schema.hpp" @ONLY)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${GG_ENGINE3D_ROOT}/playtest-replay.schema.json")

add_library(gg_scene3d STATIC "${GG_ENGINE3D_ROOT}/scene3d.cpp" "${GG_ENGINE3D_ROOT}/glb3d.cpp")
target_compile_features(gg_scene3d PUBLIC cxx_std_20)
set_target_properties(gg_scene3d PROPERTIES CXX_SCAN_FOR_MODULES OFF POSITION_INDEPENDENT_CODE ON ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}")
target_include_directories(gg_scene3d PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/generated")
target_link_libraries(gg_scene3d PUBLIC gg_values)

if(GG_BUILD_ENGINE3D)
  if(NOT GG_CPU STREQUAL "x64" OR NOT WIN32)
    message(FATAL_ERROR "GG_BUILD_ENGINE3D currently supports the verified Windows x64 Jolt adapter only")
  endif()
  set(GG_JOLT_PHYSICS_ROOT "${GG_JOLT_PHYSICS_ROOT}" CACHE PATH "Jolt Physics v5.4.0 source root")
  if(NOT EXISTS "${GG_JOLT_PHYSICS_ROOT}/Jolt/Jolt.cmake")
    message(FATAL_ERROR "GG_JOLT_PHYSICS_ROOT must name the pinned Jolt v5.4.0 source checkout")
  endif()
  set(ENABLE_INSTALL OFF CACHE BOOL "" FORCE)
  set(ENABLE_OBJECT_STREAM OFF CACHE BOOL "" FORCE)
  set(GENERATE_DEBUG_SYMBOLS OFF CACHE BOOL "" FORCE)
  set(DEBUG_RENDERER_IN_DEBUG_AND_RELEASE OFF CACHE BOOL "" FORCE)
  set(PROFILER_IN_DEBUG_AND_RELEASE OFF CACHE BOOL "" FORCE)
  set(DEBUG_RENDERER_IN_DISTRIBUTION OFF CACHE BOOL "" FORCE)
  set(PROFILER_IN_DISTRIBUTION OFF CACHE BOOL "" FORCE)
  set(OVERRIDE_CXX_FLAGS OFF CACHE BOOL "" FORCE)
  set(CROSS_PLATFORM_DETERMINISTIC ON CACHE BOOL "" FORCE)
  set(PHYSICS_REPO_ROOT "${GG_JOLT_PHYSICS_ROOT}/")
  set(USE_SSE4_2 ON)
  set(USE_ASSERTS OFF)
  set(BUILD_SHARED_LIBS OFF)
  include("${GG_JOLT_PHYSICS_ROOT}/Jolt/Jolt.cmake")
  # Jolt.cmake会修改目录默认值；目标已创建后立即恢复，后续自有目标仍为C++20。
  set(CMAKE_CXX_STANDARD 20)
  set(CMAKE_CXX_STANDARD_REQUIRED ON)
  set(CMAKE_CXX_EXTENSIONS OFF)
  set_target_properties(Jolt PROPERTIES ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}")
  # 锁定libc++不再保证传递包含type_traits，只对上游目标显式补齐。
  if(CMAKE_CXX_COMPILER_ID STREQUAL "Clang")
    target_compile_options(Jolt PRIVATE -include type_traits)
  endif()

  add_library(gg_engine3d STATIC "${GG_ENGINE3D_ROOT}/runtime3d.cpp" "${GG_ENGINE3D_ROOT}/mesh_cooker.cpp" "${GG_ENGINE3D_ROOT}/playtest3d.cpp" "${GG_ENGINE3D_ROOT}/playtest_service.cpp" "${GG_ENGINE3D_ROOT}/jolt_world.cpp")
  target_include_directories(gg_engine3d PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/generated")
  target_compile_features(gg_engine3d PUBLIC cxx_std_20)
  set_target_properties(gg_engine3d PROPERTIES CXX_SCAN_FOR_MODULES OFF POSITION_INDEPENDENT_CODE ON ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}")
  target_link_libraries(gg_engine3d PUBLIC gg_scene3d PRIVATE Jolt)

  enable_testing()
  add_executable(gg-engine3d-tests
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_test_main.cpp"
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_scene_tests.cpp"
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_glb_tests.cpp"
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_runtime_tests.cpp"
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_mesh_tests.cpp")
  target_compile_features(gg-engine3d-tests PRIVATE cxx_std_20)
  set_target_properties(gg-engine3d-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_link_libraries(gg-engine3d-tests PRIVATE gg_engine3d)
  if(WIN32)
    target_link_options(gg-engine3d-tests PRIVATE -static)
  endif()
  add_test(NAME engine3d.scene COMMAND gg-engine3d-tests scene)
  add_test(NAME engine3d.glb COMMAND gg-engine3d-tests glb)
  add_test(NAME engine3d.runtime COMMAND gg-engine3d-tests runtime)

  add_executable(gg-engine3d-authoring-tests
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_authoring_tests.cpp"
    "${GG_ENGINE3D_ROOT}/../core/tasks/core.cpp"
    "${GG_ENGINE3D_ROOT}/../core/schema/request.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/session.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/migration.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/references.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/assets.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/proposal.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/catalog.cpp"
    "${GG_ENGINE3D_ROOT}/../platform/platform.cpp")
  target_include_directories(gg-engine3d-authoring-tests PRIVATE "${CMAKE_BINARY_DIR}/generated")
  target_compile_features(gg-engine3d-authoring-tests PRIVATE cxx_std_20)
  set_target_properties(gg-engine3d-authoring-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_compile_definitions(gg-engine3d-authoring-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-engine3d-authoring-tests PRIVATE gg_repository bcrypt)
  if(WIN32)
    target_link_options(gg-engine3d-authoring-tests PRIVATE -static)
  endif()
  get_filename_component(GG_ENGINE3D_TOOLCHAIN_BIN "${CMAKE_CXX_COMPILER}" DIRECTORY)
  add_test(NAME engine3d.authoring COMMAND gg-engine3d-authoring-tests "${CMAKE_BINARY_DIR}/authoring-smoke")
  set_tests_properties(engine3d.authoring PROPERTIES ENVIRONMENT "PATH=${GG_ENGINE3D_TOOLCHAIN_BIN}\;$ENV{PATH}")

  add_executable(gg-engine3d-asset-tests
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_asset_tests.cpp"
    "${GG_ENGINE3D_ROOT}/../core/tasks/core.cpp"
    "${GG_ENGINE3D_ROOT}/../core/schema/request.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/session.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/migration.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/references.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/assets.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/proposal.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/catalog.cpp"
    "${GG_ENGINE3D_ROOT}/../platform/platform.cpp")
  target_include_directories(gg-engine3d-asset-tests PRIVATE "${CMAKE_BINARY_DIR}/generated")
  target_compile_features(gg-engine3d-asset-tests PRIVATE cxx_std_20)
  set_target_properties(gg-engine3d-asset-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_compile_definitions(gg-engine3d-asset-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-engine3d-asset-tests PRIVATE gg_repository bcrypt)
  if(WIN32)
    target_link_options(gg-engine3d-asset-tests PRIVATE -static)
  endif()
  add_test(NAME engine3d.asset COMMAND gg-engine3d-asset-tests "${CMAKE_BINARY_DIR}/asset-smoke")
  set_tests_properties(engine3d.asset PROPERTIES ENVIRONMENT "PATH=${GG_ENGINE3D_TOOLCHAIN_BIN}\;$ENV{PATH}")
  add_test(NAME engine3d.mesh COMMAND gg-engine3d-tests mesh)
  add_executable(gg-engine3d-playtest-tests
    "${GG_ENGINE3D_ROOT}/../tests/engine3d_playtest_tests.cpp")
  target_compile_features(gg-engine3d-playtest-tests PRIVATE cxx_std_20)
  set_target_properties(gg-engine3d-playtest-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_link_libraries(gg-engine3d-playtest-tests PRIVATE gg_engine3d)
  if(WIN32)
    target_link_options(gg-engine3d-playtest-tests PRIVATE -static)
  endif()
  add_test(NAME engine3d.playtest COMMAND gg-engine3d-playtest-tests)
  add_executable(gg-playtest3d
    "${GG_ENGINE3D_ROOT}/../tools/playtest3d-driver/main.cpp"
    "${GG_ENGINE3D_ROOT}/../platform/platform.cpp")
  target_compile_features(gg-playtest3d PRIVATE cxx_std_20)
  set_target_properties(gg-playtest3d PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_include_directories(gg-playtest3d PRIVATE
    "${CMAKE_CURRENT_BINARY_DIR}/generated"
    "${GG_ENGINE3D_ROOT}/.."
    "${GG_ENGINE3D_ROOT}/../tests"
    "${GG_ENGINE3D_ROOT}/../sdk/include")
  target_compile_definitions(gg-playtest3d PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-playtest3d PRIVATE gg_engine3d gg_repository gg_compiler gg_runtime ggcore bcrypt)
  if(WIN32)
    target_link_options(gg-playtest3d PRIVATE -static)
  endif()
  # 两代射击规则经真实 Core 任务入口验证：v2 身份独立、v1 字节不变、同快照不可混写。
  add_executable(gg-scene3d-fps-rules-tests
    "${GG_ENGINE3D_ROOT}/../tests/scene3d_fps_rules_v2_tests.cpp"
    "${GG_ENGINE3D_ROOT}/../core/tasks/core.cpp"
    "${GG_ENGINE3D_ROOT}/../core/schema/request.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/session.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/migration.cpp"
    "${GG_ENGINE3D_ROOT}/../core/application/references.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/assets.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/proposal.cpp"
    "${GG_ENGINE3D_ROOT}/../core/assets/catalog.cpp"
    "${GG_ENGINE3D_ROOT}/../platform/platform.cpp")
  target_include_directories(gg-scene3d-fps-rules-tests PRIVATE "${CMAKE_BINARY_DIR}/generated")
  target_compile_features(gg-scene3d-fps-rules-tests PRIVATE cxx_std_20)
  set_target_properties(gg-scene3d-fps-rules-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_compile_definitions(gg-scene3d-fps-rules-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-scene3d-fps-rules-tests PRIVATE gg_repository bcrypt)
  if(WIN32)
    target_link_options(gg-scene3d-fps-rules-tests PRIVATE -static)
  endif()
  add_test(NAME scene3d.fps_rules COMMAND gg-scene3d-fps-rules-tests "${CMAKE_BINARY_DIR}/fps-rules-smoke")
  set_tests_properties(scene3d.fps_rules PROPERTIES ENVIRONMENT "PATH=${GG_ENGINE3D_TOOLCHAIN_BIN}\;$ENV{PATH}")
  get_filename_component(GG_PLAYTEST_TOOLCHAIN_BIN "${CMAKE_CXX_COMPILER}" DIRECTORY)
endif()






