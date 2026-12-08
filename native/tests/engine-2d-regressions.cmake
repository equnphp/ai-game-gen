# 2D 引擎在制模块的合并回归入口，避免每个测试片段各开一个构建目录。
# 用法：-DGG_ENABLE_PHYSICS_DEV=ON -DCMAKE_PROJECT_GameGenCore_INCLUDE=<此文件>，再运行 ctest。
# CMAKE_PROJECT_INCLUDE 在 project() 结束时执行，早于主入口登记编译和链接选项；
# 因此除自带 deferred 的片段外，其余片段推迟到目录末尾再登记，测试目标与正式目标使用同一套受控选项。
enable_testing()
include("${CMAKE_CURRENT_LIST_DIR}/physics-world.cmake")

function(gg_add_engine_2d_regressions)
  foreach(fragment sprite-frame sprite-world sprite-host-protocol touch-router audio_pcm audio_voices audio-wav
                  audio-runtime physics-query animation game-webaudio game-touch apk-prepare)
    include("${CMAKE_CURRENT_FUNCTION_LIST_DIR}/${fragment}.cmake")
  endforeach()
  # 独立 WAV 加工器的 CLI 冒烟片段随工具目录维护。
  include("${CMAKE_CURRENT_FUNCTION_LIST_DIR}/../tools/wav-cooker/tests/wav-cooker.cmake")
endfunction()
cmake_language(DEFER CALL gg_add_engine_2d_regressions)