# 整段 WAV 首变体的端到端开发驱动：真实 cooker → Artifact → RuntimePort → 宿主回执。
# 只在开启 GG_ENABLE_AUDIO_DEV 的构建里登记；输出目录是构建树内的新目录。
if(TARGET gg-audio-dev)
  add_test(NAME audio-dev.play COMMAND ${CMAKE_COMMAND}
    "-DCOMMAND=$<TARGET_FILE:gg-audio-dev>"
    "-DWAV=${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors/golden.wav"
    "-DMETADATA=${CMAKE_CURRENT_LIST_DIR}/audio-wav-vectors/golden.metadata.json"
    "-DOUTPUT=${CMAKE_CURRENT_BINARY_DIR}/audio-dev-receipt"
    -P "${CMAKE_CURRENT_LIST_DIR}/audio-dev-play.cmake")
endif()