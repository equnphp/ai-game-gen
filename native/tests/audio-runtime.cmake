# 整段 WAV 首变体的端到端开发驱动：真实 cooker → Artifact → RuntimePort → 宿主回执。
# 只在开启 GG_ENABLE_AUDIO_DEV 的构建里登记；输出目录是构建树内的新目录。
if(TARGET gg-audio-dev)
  add_test(NAME audio-dev.play COMMAND ${CMAKE_COMMAND}
    "-DCOMMAND=$<TARGET_FILE:gg-audio-dev>"
    "-DWAV=${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors/golden.wav"
    "-DMETADATA=${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors/golden.metadata.json"
    "-DOUTPUT=${CMAKE_CURRENT_BINARY_DIR}/audio-dev-receipt"
    -P "${CMAKE_CURRENT_LIST_DIR}/audio-dev-play.cmake")
  # 来源路由的端到端测试目标：真实 Core 建工程并保留快照。Core 能登记音频资产后再登记 CTest。
  add_executable(gg-audio-source-tests
    "${CMAKE_CURRENT_LIST_DIR}/audio_source_tests.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../artifact/audio/wav_compile.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/tasks/core.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/schema/request.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/session.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/migration.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/references.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/assets.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/proposal.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/catalog.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../platform/platform.cpp")
  target_include_directories(gg-audio-source-tests PRIVATE "${CMAKE_BINARY_DIR}/generated")
  target_compile_features(gg-audio-source-tests PRIVATE cxx_std_20)
  set_target_properties(gg-audio-source-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_compile_definitions(gg-audio-source-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-audio-source-tests PRIVATE gg_repository gg_runtime gg_compiler bcrypt)
  target_link_options(gg-audio-source-tests PRIVATE -static)

  # 正式来源路由的端到端测试：真实 Core 建工程并保留快照，再从只读快照编译。
  add_test(NAME audio-dev.source COMMAND gg-audio-source-tests "${CMAKE_BINARY_DIR}/audio-source-smoke"
    "${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors")
  set_tests_properties(audio-dev.source PROPERTIES ENVIRONMENT "PATH=${GG_AUDIO_TOOLCHAIN_BIN}\;$ENV{PATH}")
  # 包层能力声明的四种回执：无图、普通 Graph1、含 AUDIO_PLAY、故意缺能力。
  add_executable(gg-audio-capabilities-tests
    "${CMAKE_CURRENT_LIST_DIR}/audio_capabilities_tests.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../platform/platform.cpp")
  target_compile_definitions(gg-audio-capabilities-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_include_directories(gg-audio-capabilities-tests PRIVATE "${CMAKE_BINARY_DIR}/generated" "${CMAKE_CURRENT_LIST_DIR}/../third_party/sqlite")
  target_compile_features(gg-audio-capabilities-tests PRIVATE cxx_std_20)
  set_target_properties(gg-audio-capabilities-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_link_libraries(gg-audio-capabilities-tests PRIVATE gg_compiler bcrypt)
  if(WIN32)
    target_link_options(gg-audio-capabilities-tests PRIVATE -static)
  endif()
  get_filename_component(GG_AUDIO_TOOLCHAIN_BIN "${CMAKE_CXX_COMPILER}" DIRECTORY)
  add_test(NAME audio-dev.capabilities COMMAND gg-audio-capabilities-tests "${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors")
  set_tests_properties(audio-dev.capabilities PROPERTIES ENVIRONMENT "PATH=${GG_AUDIO_TOOLCHAIN_BIN}\;$ENV{PATH}")
  # H5 WebAudio 私有路由端到端：真实 Core 快照 → C++ Artifact prepare/execute → 私有槽落盘。
  add_executable(gg-h5-webaudio-route-tests
    "${CMAKE_CURRENT_LIST_DIR}/h5_webaudio_route_tests.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../artifact/abi.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../artifact/build.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../artifact/audio/wav_compile.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../artifact/h5/webaudio_compile.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/tasks/core.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/schema/request.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/session.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/migration.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/application/references.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/assets.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/proposal.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../core/assets/catalog.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../platform/platform.cpp")
  target_compile_definitions(gg-h5-webaudio-route-tests PRIVATE GG_ARTIFACT_BUILD GG_AUDIO_DEV=1)
  target_include_directories(gg-h5-webaudio-route-tests PRIVATE "${CMAKE_BINARY_DIR}/generated")
  target_compile_features(gg-h5-webaudio-route-tests PRIVATE cxx_std_20)
  set_target_properties(gg-h5-webaudio-route-tests PROPERTIES CXX_SCAN_FOR_MODULES OFF)
  target_compile_definitions(gg-h5-webaudio-route-tests PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-h5-webaudio-route-tests PRIVATE gg_repository gg_runtime gg_compiler bcrypt)
  target_link_options(gg-h5-webaudio-route-tests PRIVATE -static)
  add_test(NAME h5-webaudio.route COMMAND gg-h5-webaudio-route-tests
    "${CMAKE_BINARY_DIR}/h5-webaudio-route-smoke"
    "${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors")
  set_tests_properties(h5-webaudio.route PROPERTIES ENVIRONMENT "PATH=${GG_AUDIO_TOOLCHAIN_BIN}\;$ENV{PATH}")
endif()
