# 独立基础验证覆盖逻辑请求及真实协议形状，不接设备播放器。
enable_testing()
add_executable(gg-audio-voices-tests
  "${CMAKE_CURRENT_LIST_DIR}/audio_voices_tests.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../engine/audio_voices.cpp")
target_compile_features(gg-audio-voices-tests PRIVATE cxx_std_20)
set_target_properties(gg-audio-voices-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-audio-voices-tests PRIVATE gg_runtime)
add_test(NAME audio-voices.basic COMMAND gg-audio-voices-tests)
