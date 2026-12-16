cmake_minimum_required(VERSION 3.22.1)
project(omamic_phone LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(oboe REQUIRED CONFIG)

if(NOT DEFINED OMAMIC_RUST_LIB_DIR)
    message(FATAL_ERROR "OMAMIC_RUST_LIB_DIR must point at the Gradle-built Rust static libraries")
endif()
set(OMAMIC_RUST_STATICLIB "${OMAMIC_RUST_LIB_DIR}/${ANDROID_ABI}/libomamic_phone.a")
if(NOT EXISTS "${OMAMIC_RUST_STATICLIB}")
    message(FATAL_ERROR "Rust static library not found: ${OMAMIC_RUST_STATICLIB}")
endif()

add_library(omamic_phone SHARED oboe_adapter.cpp)
target_compile_options(omamic_phone PRIVATE -Wall -Wextra -Werror)

target_link_libraries(omamic_phone PRIVATE
    "-Wl,--whole-archive"
    "${OMAMIC_RUST_STATICLIB}"
    "-Wl,--no-whole-archive"
    oboe::oboe
    log
)
target_link_options(omamic_phone PRIVATE
    "-Wl,--gc-sections"
    "-Wl,-z,max-page-size=16384,-z,common-page-size=16384"
)

target_link_options(omamic_phone PRIVATE "$<$<NOT:$<CONFIG:Debug>>:-Wl,--strip-debug>")
