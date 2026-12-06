# 从受管 Core 固定快照编译，使用共享 RuntimePort 和真实标量物理后端。
add_executable(gg-physics-dev main.cpp "${CMAKE_CURRENT_SOURCE_DIR}/../../platform/platform.cpp")
target_compile_features(gg-physics-dev PRIVATE cxx_std_20)
set_target_properties(gg-physics-dev PROPERTIES CXX_SCAN_FOR_MODULES OFF)
target_link_libraries(gg-physics-dev PRIVATE gg_repository gg_runtime)
if(WIN32)
  target_compile_definitions(gg-physics-dev PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
  target_link_libraries(gg-physics-dev PRIVATE bcrypt)
endif()
