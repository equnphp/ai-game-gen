# 私有触控桥 gg-game-touch/1 的回归片段；由 engine-2d-regressions.cmake 统一登记。
# abi.cpp 与 identity.cpp 按真实生产源码编入，PNG 档身份由片段生成；宿主替身经 gg_host_bridge 复制消息。
# 每个用例文件独立成可执行文件，不同会话各自维护自己的用例文件。
enable_testing()

if(TARGET gg_runtime)
  set(GG_TOUCH_DIR "${CMAKE_CURRENT_BINARY_DIR}/gg-game-touch-abi.generated")
  file(MAKE_DIRECTORY "${GG_TOUCH_DIR}")
  string(SHA256 GG_TOUCH_HASH "sprite-world-test-profile-identity")
  string(SHA256 GG_TOUCH_BUILD "game-touch-test-build:abi")
  file(WRITE "${GG_TOUCH_DIR}/game-build.hpp"
"#pragma once
namespace gg::game {
inline constexpr char profile_id[]=\"gg-wasm32-graph1-sprite-png-dev-1\";
inline constexpr char profile_hash[]=\"sha256:${GG_TOUCH_HASH}\";
inline constexpr char runtime_build[]=\"gg-game-abi1.1-${GG_TOUCH_BUILD}\";
inline constexpr bool development=true;
}
")
  function(gg_game_touch_test target test_name source)
    add_executable(${target}
      "${source}"
      "${CMAKE_CURRENT_LIST_DIR}/../game/abi.cpp"
      "${CMAKE_CURRENT_LIST_DIR}/../game/identity.cpp"
      "${CMAKE_CURRENT_LIST_DIR}/../third_party/mbedtls/library/aes.c"
      "${CMAKE_CURRENT_LIST_DIR}/../third_party/mbedtls/library/ctr_drbg.c")
    target_include_directories(${target} PRIVATE
      "${CMAKE_CURRENT_LIST_DIR}/.."
      "${CMAKE_CURRENT_LIST_DIR}/../third_party/mbedtls/include"
      "${CMAKE_CURRENT_LIST_DIR}/../cmake"
      "${GG_TOUCH_DIR}")
    target_compile_definitions(${target} PRIVATE
      MBEDTLS_CONFIG_FILE="gg_mbedtls_config.h" GG_GAME_IDENTITY)
    target_compile_features(${target} PRIVATE cxx_std_20)
    set_target_properties(${target} PROPERTIES CXX_SCAN_FOR_MODULES OFF)
    target_link_libraries(${target} PRIVATE gg_runtime)
    # identity.cpp 在 Windows 原生回归里用 BCryptGenRandom 提供熵源。
    if(WIN32)
      target_link_libraries(${target} PRIVATE bcrypt)
    endif()
    add_test(NAME ${test_name} COMMAND ${target})
  endfunction()
  # 主路径：已绘制帧命中、整批提交、取消与帧未绘制。
  gg_game_touch_test(gg-game-touch-abi game.touch.bridge "${CMAKE_CURRENT_LIST_DIR}/game_touch_tests.cpp")
  # 失败路径：批内中途无效事件、过期表面、重入与模块失败，由测试员会话维护用例文件。
  gg_game_touch_test(gg-game-touch-batch game.touch.batch "${CMAKE_CURRENT_LIST_DIR}/game_touch_batch_tests.cpp")
endif()