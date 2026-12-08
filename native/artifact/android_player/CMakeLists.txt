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

# 共享模块保留私有 ABI，导出表不暴露静态库的实现符号。
set(GG_ASSEMBLER_GENERATED "${CMAKE_CURRENT_BINARY_DIR}/generated")
file(MAKE_DIRECTORY "${GG_ASSEMBLER_GENERATED}")
if(NOT EXISTS "${GG_ASSEMBLER_GENERATED}/apk-assembler-build-id.hpp")
    # 配置只创建探针占位头，不能覆盖驱动已经生成的真实身份。
    file(WRITE "${GG_ASSEMBLER_GENERATED}/apk-assembler-build-id.hpp"
        "#define GG_APK_ASSEMBLER_BUILD_ID \"gg-apk-asm-1-pending\"\n")
endif()
add_library(gg_android_player_assembler SHARED package_c.cpp)
target_include_directories(gg_android_player_assembler PRIVATE
    "${GG_ASSEMBLER_GENERATED}" "${GG_MBED}/include" "${GG_NATIVE}/cmake" "${GG_NATIVE}/third_party/json")
target_compile_definitions(gg_android_player_assembler PRIVATE GG_ASSEMBLER_EMBED_BUILD_ID=1)
target_link_libraries(gg_android_player_assembler PRIVATE gg_android_player_unsigned)
set_target_properties(gg_android_player_assembler PROPERTIES OUTPUT_NAME gg_android_player_assembler)
if(ANDROID)
    target_link_options(gg_android_player_assembler PRIVATE
        "-Wl,-soname,libgg_android_player_assembler.so" "-Wl,-z,max-page-size=16384"
        "-Wl,--version-script=${CMAKE_CURRENT_SOURCE_DIR}/assembler.exports")
    set_property(TARGET gg_android_player_assembler APPEND PROPERTY LINK_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/assembler.exports")
elseif(WIN32)
    # MinGW 默认给 DLL 加 lib 前缀，安装合同要求 Windows 文件名不带该前缀。
    set_target_properties(gg_android_player_assembler PROPERTIES PREFIX "")
    target_sources(gg_android_player_assembler PRIVATE assembler.def)
    if(MINGW)
        # 受管宿主不搜索工具链目录，运行库必须随模块静态链接。
        target_link_options(gg_android_player_assembler PRIVATE -static)
    endif()
endif()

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
    enable_testing()
    find_package(Python3 REQUIRED COMPONENTS Interpreter)
    get_filename_component(GG_PROJECT_ROOT "${GG_NATIVE}/.." ABSOLUTE)
    set(GG_ASSEMBLER_CONTRACT "${GG_PROJECT_ROOT}/architecture/full-local-v1/packages/android-apk-assembler-private-abi.1")
    if(ANDROID)
        set(GG_ASSEMBLER_PLATFORM android-arm64)
    elseif(WIN32)
        set(GG_ASSEMBLER_PLATFORM windows-x64)
    endif()
    if(GG_ASSEMBLER_PLATFORM)
        # 身份测试会重新构建模块，必须避免与其他模块测试并发。
        add_test(NAME android-player.build-identity COMMAND "${Python3_EXECUTABLE}" -I -B -S
            "${CMAKE_CURRENT_SOURCE_DIR}/build_identity.py"
            --root "${GG_PROJECT_ROOT}" --build "${CMAKE_CURRENT_BINARY_DIR}"
            --ninja "${CMAKE_MAKE_PROGRAM}" --abi "${GG_ASSEMBLER_CONTRACT}/abi-v1.json"
            --contract "${GG_ASSEMBLER_CONTRACT}/assembler-contract.schema.json"
            --build-identity "${GG_ASSEMBLER_PLATFORM}")
        set_tests_properties(android-player.build-identity PROPERTIES RUN_SERIAL TRUE)
        add_test(NAME android-player.identity-rejects-mismatch COMMAND "${Python3_EXECUTABLE}" -I -B -S
            "${CMAKE_CURRENT_SOURCE_DIR}/build_identity_tests.py" "${GG_PROJECT_ROOT}"
            "${CMAKE_CURRENT_BINARY_DIR}" "${CMAKE_MAKE_PROGRAM}"
            "${GG_ASSEMBLER_CONTRACT}/abi-v1.json" "${GG_ASSEMBLER_CONTRACT}/assembler-contract.schema.json")
        set_tests_properties(android-player.identity-rejects-mismatch PROPERTIES RUN_SERIAL TRUE)
    endif()
    if(ANDROID)
        add_test(NAME android-player.module-layout COMMAND "${Python3_EXECUTABLE}"
            "${CMAKE_CURRENT_SOURCE_DIR}/assembler_module_tests.py" elf "${CMAKE_READELF}"
            "$<TARGET_FILE:gg_android_player_assembler>")
    elseif(WIN32)
        add_test(NAME android-player.module-layout COMMAND "${Python3_EXECUTABLE}"
            "${CMAKE_CURRENT_SOURCE_DIR}/assembler_module_tests.py" pe "${CMAKE_OBJDUMP}"
            "$<TARGET_FILE:gg_android_player_assembler>")
    endif()
    if(GG_ASSEMBLER_PLATFORM)
        set_tests_properties(android-player.module-layout PROPERTIES DEPENDS android-player.build-identity)
    endif()
    add_executable(gg-android-player-inventory-tests inventory_limit_tests.cpp)
    target_include_directories(gg-android-player-inventory-tests PRIVATE "${GG_NATIVE}/third_party/json")
    target_link_libraries(gg-android-player-inventory-tests PRIVATE gg_android_player_unsigned)
    set(GG_ANDROID_PLAYER_TEST_MODEL "" CACHE FILEPATH "Assembly fixture for inventory boundary test")
    if(GG_ANDROID_PLAYER_TEST_MODEL)
        add_test(NAME android-player.inventory COMMAND gg-android-player-inventory-tests "${GG_ANDROID_PLAYER_TEST_MODEL}")
    endif()
    # 夹具比较实际共享模块的输出与现有 CLI 的输出。
    if(NOT ANDROID)
        add_executable(gg-android-player-cabi-tests package_c_tests.cpp)
        target_include_directories(gg-android-player-cabi-tests PRIVATE "${GG_NATIVE}/third_party/json")
        target_link_libraries(gg-android-player-cabi-tests PRIVATE gg_android_player_assembler gg_android_player_unsigned)
        set(GG_ANDROID_PLAYER_TEST_APK "" CACHE FILEPATH "Unsigned APK produced by the existing CLI")
        if(GG_ANDROID_PLAYER_TEST_MODEL AND GG_ANDROID_PLAYER_TEST_APK)
            add_test(NAME android-player.cabi COMMAND gg-android-player-cabi-tests "${GG_ANDROID_PLAYER_TEST_MODEL}" "${GG_ANDROID_PLAYER_TEST_APK}")
        endif()
    endif()
endif()
