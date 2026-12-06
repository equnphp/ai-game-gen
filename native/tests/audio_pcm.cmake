# 仅在独立基础自测配置中连接 PCM 校验与真实摘要实现。
enable_testing()
add_executable(gg-audio-pcm-tests
  "${CMAKE_CURRENT_LIST_DIR}/audio_pcm_tests.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../engine/audio_pcm.cpp")
target_compile_features(gg-audio-pcm-tests PRIVATE cxx_std_20)
set_target_properties(gg-audio-pcm-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-audio-pcm-tests PRIVATE gg_runtime)
add_test(NAME audio-pcm.basic COMMAND gg-audio-pcm-tests)
