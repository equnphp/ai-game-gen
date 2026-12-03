# 只编译固定提交的 Box2D 核心。不执行上游构建入口，因此无 FetchContent、样例或测试。
include_guard(GLOBAL)
set(GG_BOX2D_ROOT "${CMAKE_CURRENT_LIST_DIR}/../third_party/box2d")
set(GG_BOX2D_UNITS
  aabb arena_allocator array bitset body broad_phase constraint_graph contact contact_solver
  core distance distance_joint dynamic_tree geometry hull id_pool island joint manifold math_functions
  motor_joint mouse_joint mover prismatic_joint revolute_joint sensor shape solver solver_set table
  timer types weld_joint wheel_joint world)
list(TRANSFORM GG_BOX2D_UNITS PREPEND "${GG_BOX2D_ROOT}/src/")
list(TRANSFORM GG_BOX2D_UNITS APPEND ".c")
add_library(gg_box2d_scalar STATIC ${GG_BOX2D_UNITS})
target_include_directories(gg_box2d_scalar PUBLIC "${GG_BOX2D_ROOT}/include")
set_target_properties(gg_box2d_scalar PROPERTIES
  C_STANDARD 17 C_STANDARD_REQUIRED ON C_EXTENSIONS ON
  C_VISIBILITY_PRESET hidden POSITION_INDEPENDENT_CODE ON)

# 同时禁用上游手写 SIMD 和编译器自动向量化，禁止快速浮点及融合乘加。
target_compile_definitions(gg_box2d_scalar PRIVATE BOX2D_DISABLE_SIMD)
if(CMAKE_C_COMPILER_ID MATCHES "Clang|GNU" AND NOT CMAKE_C_COMPILER_FRONTEND_VARIANT STREQUAL "MSVC")
  target_compile_options(gg_box2d_scalar PRIVATE -fno-fast-math -ffp-contract=off)
  if(CMAKE_C_COMPILER_ID MATCHES "Clang")
    target_compile_options(gg_box2d_scalar PRIVATE -fno-vectorize -fno-slp-vectorize)
  else()
    target_compile_options(gg_box2d_scalar PRIVATE -fno-tree-loop-vectorize -fno-tree-slp-vectorize)
  endif()
  if(EMSCRIPTEN)
    target_compile_options(gg_box2d_scalar PRIVATE -mno-simd128 -mno-relaxed-simd)
  endif()
elseif(MSVC)
  target_compile_options(gg_box2d_scalar PRIVATE /fp:strict)
  if(CMAKE_C_COMPILER_ID MATCHES "Clang")
    target_compile_options(gg_box2d_scalar PRIVATE /clang:-fno-vectorize /clang:-fno-slp-vectorize)
  else()
    target_compile_options(gg_box2d_scalar PRIVATE /Qvec-)
  endif()
else()
  message(FATAL_ERROR "Unsupported compiler for the scalar Box2D profile: ${CMAKE_C_COMPILER_ID}")
endif()
if(UNIX AND NOT APPLE AND NOT EMSCRIPTEN)
  target_link_libraries(gg_box2d_scalar PUBLIC m)
endif()
