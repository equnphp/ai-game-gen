# 在 gg_values 定义之后加载；静态库与开发 CLI 不负责选择 Artifact 路由。
add_library(gg_godot_scene_writer STATIC scene_writer.cpp graph_writer.cpp)
target_link_libraries(gg_godot_scene_writer PUBLIC gg_values PRIVATE gg_compiler)
target_compile_features(gg_godot_scene_writer PUBLIC cxx_std_20)
set_target_properties(gg_godot_scene_writer PROPERTIES POSITION_INDEPENDENT_CODE ON)

# 独立的快照适配可由 Artifact 复用其平台端口和只读事务。
add_library(gg_godot_snapshot_writer STATIC "${CMAKE_CURRENT_LIST_DIR}/snapshot_writer.cpp")
target_link_libraries(gg_godot_snapshot_writer PUBLIC gg_godot_scene_writer gg_repository)
set_target_properties(gg_godot_snapshot_writer PROPERTIES POSITION_INDEPENDENT_CODE ON)

option(GG_BUILD_GODOT_SCENE_DRIVER "Build the Godot scene writer development CLI" OFF)
if(GG_BUILD_GODOT_SCENE_DRIVER)
  add_executable(gg-godot-scene-writer "${CMAKE_CURRENT_LIST_DIR}/cli.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../../platform/platform.cpp")
  target_link_libraries(gg-godot-scene-writer PRIVATE gg_godot_snapshot_writer)
  if(WIN32)
    target_compile_definitions(gg-godot-scene-writer PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX _WIN32_WINNT=0x0A00)
    target_link_libraries(gg-godot-scene-writer PRIVATE bcrypt)
  endif()
  if(MINGW)
    target_link_options(gg-godot-scene-writer PRIVATE -static)
  endif()
endif()
