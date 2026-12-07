# 3D playtest driver smoke test (basic only, full regression in playtest unit tests).
set(ENV{PATH} "${TOOLCHAIN_BIN};${BUILD_DIR};$ENV{PATH}")
file(REMOVE_RECURSE "${ROOT}")
file(MAKE_DIRECTORY "${ROOT}")

execute_process(
    COMMAND "${DRIVER}" setup-route "${ROOT}" "Playtest.ggproject"
    RESULT_VARIABLE code OUTPUT_VARIABLE setup_out ERROR_QUIET)
if(NOT code EQUAL 0)
    message(FATAL_ERROR "setup-route failed")
endif()

execute_process(
    COMMAND "${DRIVER}" example-inputs "${ROOT}/inputs.json"
    RESULT_VARIABLE code)
if(NOT code EQUAL 0)
    message(FATAL_ERROR "example-inputs failed")
endif()

string(REGEX MATCH "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}" scene_id "${setup_out}")
execute_process(
    COMMAND "${DRIVER}" capture "${ROOT}" "Playtest.ggproject" "${scene_id}" preview "${ROOT}/inputs.json" "dev" "${ROOT}/req.json"
    RESULT_VARIABLE code)
if(NOT code EQUAL 0)
    message(FATAL_ERROR "capture failed")
endif()

execute_process(
    COMMAND "${DRIVER}" run "${ROOT}/Playtest.ggproject/project.sqlite" "${ROOT}/req.json" "${ROOT}/response.json"
    RESULT_VARIABLE code)
if(NOT code EQUAL 0)
    message(FATAL_ERROR "run failed")
endif()

file(READ "${ROOT}/response.json" response)
string(FIND "${response}" "completed" found)
if(found EQUAL -1)
    message(FATAL_ERROR "replay did not complete: ${response}")
endif()
message(STATUS "playtest driver smoke passed")


