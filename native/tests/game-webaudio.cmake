# GG_GAME_WEBAUDIO_PCM 开发档（H5 整段 PCM 出声）的回归片段；由 engine-2d-regressions.cmake 统一登记。
# 三个入口：PNG 档 ABI（1.0 资源通道与 SpriteHost 通道不变、音频方法仍拒绝）、
# 新档 ABI（dispatcher 正向流、拒绝路径与 2 MiB/8 MiB/64 包限额）、
# 端口级会话观察（audio_snapshot 的 unlocked 翻转与 host.runtime.release 清理）+ 目录层能力矩阵。
# PNG/WASM 入口各自嵌入一份按档位生成的 game-build.hpp 构建身份，abi.cpp 与 identity.cpp
# 按真实生产源码编入；ctr_drbg/aes 与 GG_GAME_IDENTITY 配置与 GG_RUNTIME_ONLY 的 gg_hash 一致。
enable_testing()

function(gg_add_game_webaudio_target target kind)
  if(kind STREQUAL "PORT")
    add_executable(${target} "${CMAKE_CURRENT_LIST_DIR}/game_webaudio_tests.cpp")
    target_include_directories(${target} PRIVATE "${CMAKE_CURRENT_LIST_DIR}/..")
    target_compile_definitions(${target} PRIVATE GG_GAME_WEBAUDIO_TEST_PORT)
  else()
    set(GG_WEBAUDIO_DIR "${CMAKE_CURRENT_BINARY_DIR}/${target}.generated")
    file(MAKE_DIRECTORY "${GG_WEBAUDIO_DIR}")
    if(kind STREQUAL "PNG")
      set(GG_WEBAUDIO_PROFILE_ID "gg-wasm32-graph1-sprite-png-dev-1")
      set(GG_WEBAUDIO_IDENTITY_SEED "sprite-world-test-profile-identity")
    else()
      set(GG_WEBAUDIO_PROFILE_ID "gg-wasm32-graph1-webaudio-pcm-dev-1")
      set(GG_WEBAUDIO_IDENTITY_SEED "webaudio-pcm-test-profile-identity")
    endif()
    string(SHA256 GG_WEBAUDIO_HASH "${GG_WEBAUDIO_IDENTITY_SEED}")
    string(SHA256 GG_WEBAUDIO_BUILD "game-webaudio-test-build:${kind}")
    file(WRITE "${GG_WEBAUDIO_DIR}/game-build.hpp"
"#pragma once
namespace gg::game {
inline constexpr char profile_id[]=\"${GG_WEBAUDIO_PROFILE_ID}\";
inline constexpr char profile_hash[]=\"sha256:${GG_WEBAUDIO_HASH}\";
inline constexpr char runtime_build[]=\"gg-game-abi1.1-${GG_WEBAUDIO_BUILD}\";
inline constexpr bool development=true;
}
")
    add_executable(${target}
      "${CMAKE_CURRENT_LIST_DIR}/game_webaudio_tests.cpp"
      "${CMAKE_CURRENT_LIST_DIR}/../game/abi.cpp"
      "${CMAKE_CURRENT_LIST_DIR}/../game/identity.cpp"
      "${CMAKE_CURRENT_LIST_DIR}/../third_party/mbedtls/library/aes.c"
      "${CMAKE_CURRENT_LIST_DIR}/../third_party/mbedtls/library/ctr_drbg.c")
    target_include_directories(${target} PRIVATE
      "${CMAKE_CURRENT_LIST_DIR}/.."
      "${CMAKE_CURRENT_LIST_DIR}/../third_party/mbedtls/include"
      "${CMAKE_CURRENT_LIST_DIR}/../cmake"
      "${GG_WEBAUDIO_DIR}")
    target_compile_definitions(${target} PRIVATE
      MBEDTLS_CONFIG_FILE="gg_mbedtls_config.h" GG_GAME_IDENTITY GG_GAME_WEBAUDIO_TEST_${kind})
  endif()
  target_compile_features(${target} PRIVATE cxx_std_20)
  set_target_properties(${target} PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_link_libraries(${target} PRIVATE gg_runtime)
  # identity.cpp 在 Windows 原生回归里用 BCryptGenRandom 提供熵源。
  if(WIN32)
    target_link_libraries(${target} PRIVATE bcrypt)
  endif()
endfunction()

if(TARGET gg_runtime)
  gg_add_game_webaudio_target(gg-game-webaudio-abi-png PNG)
  gg_add_game_webaudio_target(gg-game-webaudio-abi-wasm WASM)
  gg_add_game_webaudio_target(gg-game-webaudio-port PORT)
  foreach(vector png_channel png_rejects_audio)
    add_test(NAME "game.webaudio.${vector}" COMMAND gg-game-webaudio-abi-png "${vector}")
  endforeach()
  foreach(vector abi_dispatcher abi_limits)
    add_test(NAME "game.webaudio.${vector}" COMMAND gg-game-webaudio-abi-wasm "${vector}")
  endforeach()
  add_test(NAME "game.webaudio.catalog_capabilities" COMMAND gg-game-webaudio-port catalog_capabilities)
  add_test(NAME "game.webaudio.port_session" COMMAND gg-game-webaudio-port port_session)
  add_test(NAME "game.webaudio.port_play" COMMAND gg-game-webaudio-port port_play)
  add_test(NAME "game.webaudio.port_graph_play" COMMAND gg-game-webaudio-port port_graph_play)
endif()
