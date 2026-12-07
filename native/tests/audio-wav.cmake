# 整段 WAV 首变体：解码、加工键与描述符对照 engine-wav-h1-memory.1 的冻结向量。
enable_testing()
add_executable(gg-audio-wav-tests
  "${CMAKE_CURRENT_LIST_DIR}/audio_wav_tests.cpp"
  "${CMAKE_CURRENT_LIST_DIR}/../engine/audio_wav.cpp")
target_compile_features(gg-audio-wav-tests PRIVATE cxx_std_20)
set_target_properties(gg-audio-wav-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-audio-wav-tests PRIVATE gg_runtime)
target_compile_definitions(gg-audio-wav-tests PRIVATE
  "GG_WAV_VECTORS=\"${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors\"")
foreach(case golden positive decode readback)
  add_test(NAME "audio-wav.${case}" COMMAND gg-audio-wav-tests "${case}")
endforeach()
