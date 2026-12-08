cmake_minimum_required(VERSION 3.28)
project(GameGenAndroidPlayerArchive LANGUAGES C CXX)

# 固定播放器二进制容器可在 Windows 和 Android 共用；组装本身不依赖 Android SDK 工具。
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_CXX_SCAN_FOR_MODULES OFF)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

get_filename_component(GG_NATIVE "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
set(GG_MBED "${GG_NATIVE}/third_party/mbedtls")
add_library(gg_android_player_unsigned STATIC
    package.cpp
    manifest.cpp
    resources.cpp
    "${GG_MBED}/library/sha256.c"
    "${GG_MBED}/library/platform.c"
    "${GG_MBED}/library/platform_util.c")
target_compile_definitions(gg_android_player_unsigned PRIVATE MBEDTLS_CONFIG_FILE="gg_mbedtls_config.h")
target_include_directories(gg_android_player_unsigned
    PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}"
    PRIVATE "${GG_MBED}/include" "${GG_NATIVE}/cmake" "${GG_NATIVE}/third_party/json")

option(GG_ANDROID_PLAYER_BUILD_CLI "Build the isolated unsigned assembly driver" ON)
if(GG_ANDROID_PLAYER_BUILD_CLI)
    add_executable(gg-android-player-assemble cli.cpp)
    target_include_directories(gg-android-player-assemble PRIVATE "${GG_NATIVE}/third_party/json")
    target_link_libraries(gg-android-player-assemble PRIVATE gg_android_player_unsigned)
    if(MINGW)
        target_link_options(gg-android-player-assemble PRIVATE -municode)
    endif()
endif()

option(GG_ANDROID_PLAYER_BUILD_TESTS "Build the isolated player inventory boundary test" OFF)
if(GG_ANDROID_PLAYER_BUILD_TESTS)
    add_executable(gg-android-player-inventory-tests inventory_limit_tests.cpp)
    target_include_directories(gg-android-player-inventory-tests PRIVATE "${GG_NATIVE}/third_party/json")
    target_link_libraries(gg-android-player-inventory-tests PRIVATE gg_android_player_unsigned)
    set(GG_ANDROID_PLAYER_TEST_MODEL "" CACHE FILEPATH "Assembly fixture for inventory boundary test")
    if(GG_ANDROID_PLAYER_TEST_MODEL)
        enable_testing()
        add_test(NAME android-player.inventory COMMAND gg-android-player-inventory-tests "${GG_ANDROID_PLAYER_TEST_MODEL}")
    endif()
endif()
