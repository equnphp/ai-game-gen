# 主工程在 gg_values 定义后接入；开发 deferred 入口直接 include targets.cmake。
set(GG_ENGINE3D_ROOT "${CMAKE_CURRENT_LIST_DIR}")
include("${CMAKE_CURRENT_LIST_DIR}/targets.cmake")

