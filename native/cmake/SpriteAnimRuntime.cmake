# 精灵动画开发档的身份：实际编入的引擎、合同、轨道注册与工具链一起锁定；首片只开放 Windows x64。
if(NOT GG_NATIVE_PLATFORM STREQUAL "windows-x64")
  message(FATAL_ERROR "GG_ENABLE_SPRITE_ANIM_DEV requires the Windows x64 native developer adapter")
endif()
file(GLOB_RECURSE sprite_anim_inputs CONFIGURE_DEPENDS RELATIVE "${GG_SOURCE_ROOT}"
  "${GG_SOURCE_ROOT}/engine/*.cpp" "${GG_SOURCE_ROOT}/engine/*.hpp" "${GG_SOURCE_ROOT}/engine/*.json"
  "${GG_SOURCE_ROOT}/core/schema/value.*"
  "${GG_SOURCE_ROOT}/core/schema/validator.cpp" "${GG_SOURCE_ROOT}/third_party/mbedtls/library/sha256.c")
list(APPEND sprite_anim_inputs cmake/SpriteAnimRuntime.cmake cmake/RuntimeLibraries.cmake CMakeLists.txt)
list(SORT sprite_anim_inputs)
file(SHA256 "${CMAKE_C_COMPILER}" sprite_anim_cc_sha)
file(SHA256 "${CMAKE_CXX_COMPILER}" sprite_anim_cxx_sha)
string(TOUPPER "${CMAKE_BUILD_TYPE}" sprite_anim_config)
set(sprite_anim_receipt "gg-native-sprite-anim-dev-1\n${GG_NATIVE_PLATFORM}\n${CMAKE_C_COMPILER_ID}/${CMAKE_C_COMPILER_VERSION}/${sprite_anim_cc_sha}\n${CMAKE_CXX_COMPILER_ID}/${CMAKE_CXX_COMPILER_VERSION}/${sprite_anim_cxx_sha}\n${sprite_anim_config}\n${CMAKE_C_FLAGS}|${CMAKE_C_FLAGS_${sprite_anim_config}}\n${CMAKE_CXX_FLAGS}|${CMAKE_CXX_FLAGS_${sprite_anim_config}}\n")
foreach(input IN LISTS sprite_anim_inputs)
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${GG_SOURCE_ROOT}/${input}")
  file(SHA256 "${GG_SOURCE_ROOT}/${input}" source_sha)
  string(APPEND sprite_anim_receipt "${source_sha}  ${input}\n")
endforeach()
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/generated/sprite-anim-dev-inventory.txt" "${sprite_anim_receipt}")
string(SHA256 sprite_anim_digest "${sprite_anim_receipt}")
target_compile_definitions(gg_values PRIVATE GG_SPRITE_ANIM_DEV_HASH="sha256:${sprite_anim_digest}")
target_compile_definitions(gg_runtime PRIVATE GG_SPRITE_ANIM_DEV=1)
