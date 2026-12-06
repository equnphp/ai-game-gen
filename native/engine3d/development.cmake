# 主工程先定义开关；deferred入口只复用目标与CTest登记。
set(GG_ENGINE3D_ROOT "${CMAKE_CURRENT_LIST_DIR}" CACHE INTERNAL "GameGen engine3d source")
function(gg_engine3d_deferred)
  if(NOT TARGET gg_values)
    message(FATAL_ERROR "engine3d deferred entry requires gg_values")
  endif()
  include("${GG_ENGINE3D_ROOT}/targets.cmake")
endfunction()
cmake_language(DEFER CALL gg_engine3d_deferred)
