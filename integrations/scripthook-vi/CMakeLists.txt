# Builds sixm_shvi.asi, the SixM plugin for ScriptHook VI.
#
#   cargo build --release -p sixm-client-ffi          (in the SixM checkout: makes sixm.dll)
#   cmake -S integrations/scripthook-vi -B build/shvi -DSHVI_SDK=<scripthook-vi checkout>/sdk
#   cmake --build build/shvi --config Release
#
# SHVI_SDK is the `sdk` folder of a ScriptHook VI checkout. It is not part of SixM.
cmake_minimum_required(VERSION 3.20)
project(sixm_shvi C)

set(SHVI_SDK "" CACHE PATH "The sdk folder of a ScriptHook VI checkout")
set(SIXM_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../.." CACHE PATH "The SixM checkout")
set(SIXM_PROFILE "release" CACHE STRING "Cargo profile sixm.dll was built with (release or debug)")

if(NOT EXISTS "${SHVI_SDK}/include/shvi/shvi.h")
  message(FATAL_ERROR "Set -DSHVI_SDK to the sdk folder of a ScriptHook VI checkout (it holds include/shvi/shvi.h).")
endif()

set(SIXM_LIB_DIR "${SIXM_ROOT}/target/${SIXM_PROFILE}")
if(WIN32)
  set(SIXM_LINK "${SIXM_LIB_DIR}/sixm.dll.lib")
else()
  set(SIXM_LINK "${SIXM_LIB_DIR}/libsixm.so")
endif()
if(NOT EXISTS "${SIXM_LINK}")
  message(FATAL_ERROR "${SIXM_LINK} not found. Run: cargo build --${SIXM_PROFILE} -p sixm-client-ffi")
endif()

add_library(sixm_shvi SHARED sixm_plugin.c)
target_include_directories(sixm_shvi PRIVATE "${SIXM_ROOT}/include" "${SHVI_SDK}/include")
target_link_libraries(sixm_shvi PRIVATE "${SIXM_LINK}")
set_target_properties(sixm_shvi PROPERTIES PREFIX "" SUFFIX ".asi" C_STANDARD 99)
if(MSVC)
  target_compile_definitions(sixm_shvi PRIVATE _CRT_SECURE_NO_WARNINGS)
  target_compile_options(sixm_shvi PRIVATE /W4)
else()
  target_compile_options(sixm_shvi PRIVATE -Wall -Wextra)
endif()
