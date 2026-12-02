# 在 gg_values 定义之后加载；静态库与开发 CLI 不负责选择 Artifact 路由。
add_library(gg_godot_scene_writer STATIC "${CMAKE_CURRENT_LIST_DIR}/scene_writer.cpp")
target_link_libraries(gg_godot_scene_writer PUBLIC gg_values)
target_compile_features(gg_godot_scene_writer PUBLIC cxx_std_20)
set_target_properties(gg_godot_scene_writer PROPERTIES POSITION_INDEPENDENT_CODE ON)

option(GG_BUILD_GODOT_SCENE_DRIVER "Build the Godot scene writer development CLI" OFF)
if(GG_BUILD_GODOT_SCENE_DRIVER)
  add_executable(gg-godot-scene-writer "${CMAKE_CURRENT_LIST_DIR}/cli.cpp")
  target_link_libraries(gg-godot-scene-writer PRIVATE gg_godot_scene_writer)
  if(MINGW)
    target_link_options(gg-godot-scene-writer PRIVATE -static)
  endif()
endif()
