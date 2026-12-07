# 驱动要求新的输出目录；重跑测试时只清理构建树内的上一份回执。
file(REMOVE_RECURSE "${OUTPUT}")
execute_process(COMMAND "${COMMAND}" "${WAV}" "${METADATA}" "${OUTPUT}" RESULT_VARIABLE result)
if(NOT result EQUAL 0)
  message(FATAL_ERROR "gg-audio-dev failed: ${result}")
endif()