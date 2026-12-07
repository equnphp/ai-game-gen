# 从独立字节槽读取整段 WAV，经真实 cooker、Artifact、RuntimePort 与宿主回执走完首个发声路径。
add_executable(gg-audio-dev main.cpp "${CMAKE_CURRENT_SOURCE_DIR}/../../artifact/audio/wav_compile.cpp"
  "${CMAKE_CURRENT_SOURCE_DIR}/../../platform/platform.cpp")
target_compile_features(gg-audio-dev PRIVATE cxx_std_20)
set_target_properties(gg-audio-dev PROPERTIES CXX_SCAN_FOR_MODULES OFF)
# 来源路由读取生成的编译身份头文件，并复用行为图编译器。
target_include_directories(gg-audio-dev PRIVATE "${CMAKE_BINARY_DIR}/generated")
target_link_libraries(gg-audio-dev PRIVATE gg_repository gg_runtime gg_audio_runtime gg_compiler)
if(WIN32)
  target_compile_definitions(gg-audio-dev PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-audio-dev PRIVATE bcrypt)
endif()