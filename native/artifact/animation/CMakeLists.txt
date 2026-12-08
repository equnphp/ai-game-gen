# 私有动画编译入口使用已生成的编译器身份；不会反向进入原编译器身份闭包。
add_library(gg_sprite_anim_author_compile STATIC
  sprite_compile.cpp
  sprite_sources.cpp
  ../h5/sprite_compile/sprite_compile.cpp)
add_dependencies(gg_sprite_anim_author_compile gg_compiler_identity)
target_compile_features(gg_sprite_anim_author_compile PRIVATE cxx_std_20)
target_compile_options(gg_sprite_anim_author_compile PRIVATE -fno-fast-math -ffp-contract=off)
target_include_directories(gg_sprite_anim_author_compile PRIVATE "${CMAKE_BINARY_DIR}/generated")
target_link_libraries(gg_sprite_anim_author_compile PUBLIC gg_repository gg_runtime)
