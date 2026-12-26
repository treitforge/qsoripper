cmake_minimum_required(VERSION 3.20)
project(qsoripper-win32 C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)

if(MSVC)
    add_compile_options(/WX)
else()
    add_compile_options(-Werror)
endif()

add_executable(qsoripper-win32 WIN32
    src/main.c
    src/upload_review.c
    src/conflict_editor.c
    src/extra_editor.c
    src/extra_fields.c
    src/json_parser.c
    src/backend_ffi_gate.c
    resources/app.rc
)

# FFI library from the Rust qsoripper-ffi crate
# The .dll.lib import library and header are produced by `cargo build -p qsoripper-ffi`
set(FFI_ROOT "${CMAKE_SOURCE_DIR}/../../rust/qsoripper-ffi")
set(FFI_INCLUDE "${CMAKE_CURRENT_SOURCE_DIR}/include")
set(WIN32_RES_DIR "${CMAKE_CURRENT_SOURCE_DIR}/resources")

# Allow override via -DFFI_LIB_DIR for CI or custom layouts
if(NOT DEFINED FFI_LIB_DIR)
    set(FFI_LIB_DIR "${CMAKE_SOURCE_DIR}/../../rust/target/release")
endif()

target_include_directories(qsoripper-win32 PRIVATE ${FFI_INCLUDE} ${WIN32_RES_DIR})
target_link_libraries(qsoripper-win32 PRIVATE
    user32 gdi32 shell32 comctl32
)

# Enable Unicode
target_compile_definitions(qsoripper-win32 PRIVATE UNICODE _UNICODE)

# main.c defines wWinMain (Unicode GUI entry). MSVC accepts this automatically,
# but the mingw/gcc CRT defaults to looking for WinMain (ANSI). The -municode
# flag switches mingw's startup to look for wWinMain instead.
if(MINGW)
    target_link_options(qsoripper-win32 PRIVATE -municode)
endif()

if(MSVC)
    target_compile_options(qsoripper-win32 PRIVATE
        /W4
        /analyze
    )
else()
    target_compile_options(qsoripper-win32 PRIVATE -Wall -Wextra)
endif()

enable_testing()

add_executable(qsoripper-win32-backend-lifetime-tests
    tests/backend_lifetime_tests.c
    src/backend_ffi_gate.c
)
target_include_directories(qsoripper-win32-backend-lifetime-tests PRIVATE
    ${FFI_INCLUDE}
)
target_link_libraries(qsoripper-win32-backend-lifetime-tests PRIVATE
    user32
)
if(MSVC)
    target_compile_options(qsoripper-win32-backend-lifetime-tests PRIVATE /W4)
else()
    target_compile_options(qsoripper-win32-backend-lifetime-tests PRIVATE -Wall -Wextra)
endif()
add_test(
    NAME qsoripper-win32-backend-lifetime-tests
    COMMAND qsoripper-win32-backend-lifetime-tests
)

add_executable(qsoripper-win32-json-parser-tests
    tests/json_parser_tests.c
    src/json_parser.c
)
target_include_directories(qsoripper-win32-json-parser-tests PRIVATE
    ${FFI_INCLUDE}
)
if(MSVC)
    target_compile_options(qsoripper-win32-json-parser-tests PRIVATE /W4)
else()
    target_compile_options(qsoripper-win32-json-parser-tests PRIVATE -Wall -Wextra)
endif()
add_test(
    NAME qsoripper-win32-json-parser-tests
    COMMAND qsoripper-win32-json-parser-tests
)

# cppcheck static analysis
find_program(CPPCHECK_EXE NAMES cppcheck PATH_SUFFIXES Cppcheck)
if(CPPCHECK_EXE)
    message(STATUS "cppcheck found: ${CPPCHECK_EXE}")
    set(CPPCHECK_ARGS
        ${CPPCHECK_EXE}
        --enable=warning,performance,portability
        --error-exitcode=1
        --std=c11
        --suppress=missingIncludeSystem
        --suppress=missingInclude
        --inline-suppr
    )
    set_target_properties(qsoripper-win32 PROPERTIES C_CPPCHECK "${CPPCHECK_ARGS}")
else()
    message(STATUS "cppcheck not found — install it to enable static analysis")
endif()

include(CTest)
if(BUILD_TESTING)
    add_executable(qsoripper-win32-extra-fields-tests tests/extra_fields_tests.c src/extra_fields.c)
    target_include_directories(qsoripper-win32-extra-fields-tests PRIVATE src)
    add_test(NAME win32-extra-fields-tests COMMAND qsoripper-win32-extra-fields-tests)
    add_executable(qsoripper-win32-editor-dialog-tests tests/editor_dialog_tests.c
        src/extra_fields.c src/extra_editor.c src/conflict_editor.c src/upload_review.c)
    target_include_directories(qsoripper-win32-editor-dialog-tests PRIVATE src)
    target_compile_definitions(qsoripper-win32-editor-dialog-tests PRIVATE UNICODE _UNICODE)
    target_link_libraries(qsoripper-win32-editor-dialog-tests PRIVATE user32)
    add_test(NAME win32-editor-dialog-tests COMMAND qsoripper-win32-editor-dialog-tests)
    add_executable(qsoripper-win32-cli-exitcode-regression
        tests/cli_exit_code_regression.c
        src/main.c
        src/upload_review.c
        src/conflict_editor.c
        src/extra_editor.c
        src/extra_fields.c
        src/json_parser.c
        src/backend_ffi_gate.c
    )

    target_include_directories(qsoripper-win32-cli-exitcode-regression PRIVATE ${FFI_INCLUDE} ${WIN32_RES_DIR})
    target_link_libraries(qsoripper-win32-cli-exitcode-regression PRIVATE
        user32 gdi32 shell32 comctl32
    )
    target_compile_definitions(qsoripper-win32-cli-exitcode-regression PRIVATE
        UNICODE _UNICODE QSORIPPER_WIN32_TESTING
    )

    if(MSVC)
        target_compile_options(qsoripper-win32-cli-exitcode-regression PRIVATE
            /W4
            /analyze
        )
    else()
        target_compile_options(qsoripper-win32-cli-exitcode-regression PRIVATE -Wall -Wextra)
    endif()

    add_test(
        NAME win32-cli-exitcode-regression
        COMMAND qsoripper-win32-cli-exitcode-regression
    )

    add_executable(qsoripper-win32-issue-regressions
        tests/win32_issue_regressions.c
        src/main.c
        src/upload_review.c
        src/conflict_editor.c
        src/extra_editor.c
        src/extra_fields.c
        src/json_parser.c
        src/backend_ffi_gate.c
    )
    target_include_directories(qsoripper-win32-issue-regressions PRIVATE ${FFI_INCLUDE} ${WIN32_RES_DIR})
    target_link_libraries(qsoripper-win32-issue-regressions PRIVATE
        user32 gdi32 shell32 comctl32
    )
    target_compile_definitions(qsoripper-win32-issue-regressions PRIVATE
        UNICODE _UNICODE QSORIPPER_WIN32_TESTING
    )
    if(MSVC)
        target_compile_options(qsoripper-win32-issue-regressions PRIVATE
            /W4
            /analyze
        )
    else()
        target_compile_options(qsoripper-win32-issue-regressions PRIVATE -Wall -Wextra)
    endif()
    add_test(
        NAME win32-issue-regressions
        COMMAND qsoripper-win32-issue-regressions
    )

    add_executable(qsoripper-win32-cli-fallback-integration
        tests/cli_fallback_integration.c
        src/main.c
        src/upload_review.c
        src/conflict_editor.c
        src/extra_editor.c
        src/extra_fields.c
        src/json_parser.c
        src/backend_ffi_gate.c
    )
    target_include_directories(qsoripper-win32-cli-fallback-integration PRIVATE ${FFI_INCLUDE} ${WIN32_RES_DIR} src)
    target_link_libraries(qsoripper-win32-cli-fallback-integration PRIVATE user32 gdi32 shell32 comctl32)
    target_compile_definitions(qsoripper-win32-cli-fallback-integration PRIVATE UNICODE _UNICODE QSORIPPER_WIN32_TESTING)
    if(MSVC)
        target_compile_options(qsoripper-win32-cli-fallback-integration PRIVATE /W4 /analyze)
    else()
        target_compile_options(qsoripper-win32-cli-fallback-integration PRIVATE -Wall -Wextra)
    endif()
    add_test(
        NAME win32-cli-fallback-integration
        COMMAND qsoripper-win32-cli-fallback-integration
    )
    set_tests_properties(win32-cli-fallback-integration PROPERTIES SKIP_RETURN_CODE 77)
endif()
