cmake_minimum_required(VERSION 3.21)
project(zhi5_cef LANGUAGES CXX)
set(USE_SANDBOX ON CACHE BOOL "Windows sandbox" FORCE)
set(USE_INSTALLER OFF CACHE BOOL "Bundle CEF" FORCE)
set(USE_ATL OFF CACHE BOOL "No ATL" FORCE)
list(APPEND CMAKE_MODULE_PATH "${CEF_ROOT}/cmake")
find_package(CEF REQUIRED)
# The pinned Sol SDK delivers media-session and audible-state events via its
# unversioned CefDisplayHandler. Use that SDK's full interface in BOTH the
# wrapper and our client. Do not mix wrapper, bootstrap and DLL releases.
list(REMOVE_ITEM CEF_COMPILER_DEFINES "CEF_API_VERSION=CEF_API_VERSION_LAST")
list(APPEND CEF_COMPILER_DEFINES "CEF_API_VERSION=CEF_API_VERSION_EXPERIMENTAL")
if(NOT OS_WINDOWS OR NOT PROJECT_ARCH STREQUAL "x86_64")
  message(FATAL_ERROR "Requires the 64-bit Windows CEF SDK and a 64-bit host")
endif()
add_subdirectory("${CEF_LIBCEF_DLL_WRAPPER_PATH}" libcef_dll_wrapper)
add_library(zhi5 SHARED src/bridge.cc)
option(ZHI_MEDIA_QA "Muted playback metrics for isolated media tests only" OFF)
if(ZHI_MEDIA_QA)
  target_compile_definitions(zhi5 PRIVATE ZHI_MEDIA_QA=1)
endif()
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "src/page.js" "src/tools.js" "src/package.js" "src/translate.js" "src/interactions.js" "src/addon.js")
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/src/addon.js" ZHI_ADDON_SCRIPT)
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/src/interactions.js" ZHI_INTERACTIONS_SCRIPT)
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/src/translate.js" ZHI_TRANSLATE_SCRIPT)
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/src/package.js" ZHI_USER_SCRIPT)
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/src/tools.js" ZHI_TOOLS_SCRIPT)
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/src/page.js" ZHI_PAGE_SCRIPT)
# Keep each raw literal under MSVC's per-token byte limit. The generated
# program is still a single function and node --check sees the same source.
string(REPLACE "/* ZHI_PAGE_SPLIT */" ")ZhiPage\" R\"ZhiPage(" ZHI_PAGE_SCRIPT "${ZHI_PAGE_SCRIPT}")
configure_file("src/page_script.h.in" "page_script.h" @ONLY)
target_include_directories(zhi5 PRIVATE "${CMAKE_CURRENT_BINARY_DIR}")
# Ninja's /showIncludes prefix detection can miss non-English MSVC installations.
file(GLOB BRIDGE_HEADERS CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/src/*.h")
set_property(SOURCE src/bridge.cc PROPERTY OBJECT_DEPENDS "${BRIDGE_HEADERS};${CMAKE_CURRENT_BINARY_DIR}/page_script.h")
SET_LIBRARY_TARGET_PROPERTIES(zhi5)
set_property(TARGET zhi5 PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded")
target_compile_options(zhi5 PRIVATE /utf-8)
target_link_libraries(zhi5 PRIVATE "${CEF_LIB_RELEASE}" libcef_dll_wrapper ${CEF_STANDARD_LIBS} user32.lib imm32.lib shell32.lib crypt32.lib comdlg32.lib ws2_32.lib)

# The fixture can only be built by naming its target explicitly. It is not
# linked to the bridge, installed, or staged in a runtime directory.
add_library(zhi_fixture_input SHARED EXCLUDE_FROM_ALL probe/input.cc)
SET_LIBRARY_TARGET_PROPERTIES(zhi_fixture_input)
set_property(TARGET zhi_fixture_input PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded")
target_compile_options(zhi_fixture_input PRIVATE /utf-8)
target_link_libraries(zhi_fixture_input PRIVATE "${CEF_LIB_RELEASE}" libcef_dll_wrapper ${CEF_STANDARD_LIBS} user32.lib)

# The wrapper embeds __FILE__ in its argument/contract checks. Remap at
# compile time, including headers instantiated by our own translation unit.
# MSVC ignores /pathmap without /experimental:deterministic (D9007).
if(MSVC AND CMAKE_CXX_COMPILER_ID STREQUAL "MSVC")
  get_filename_component(ZHI_SOURCE_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
  file(TO_NATIVE_PATH "${ZHI_SOURCE_ROOT}" ZHI_SOURCE_PREFIX)
  file(TO_NATIVE_PATH "${CEF_ROOT}" ZHI_SDK_PREFIX)
  foreach(target IN ITEMS libcef_dll_wrapper zhi5 zhi_fixture_input)
    target_compile_options(${target} PRIVATE /experimental:deterministic
      "/pathmap:${ZHI_SDK_PREFIX}=CEF" "/pathmap:${ZHI_SOURCE_PREFIX}=ZhiSource")
  endforeach()
endif()
