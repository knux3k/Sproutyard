# Sproutyard stand-in headset driver for SteamVR (decision 0910) and its test host.
# Headers: run fetch-openvr.sh first (pinned OpenVR SDK tag, checked by SHA-256).
cmake_minimum_required(VERSION 3.22)
project(sproutyard_standin CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_VISIBILITY_PRESET hidden)

if(MSVC)
  # The OpenVR header is included as a system header, so /W4 applies to our code only.
  add_compile_options(/W4 /WX /permissive- /external:W0)
  add_compile_definitions(_CRT_SECURE_NO_WARNINGS WIN32_LEAN_AND_MEAN NOMINMAX)
else()
  add_compile_options(-Wall -Wextra -Werror -Wno-unused-parameter)
endif()

add_library(driver_sproutyard_standin SHARED driver/standin.cpp)
target_include_directories(driver_sproutyard_standin SYSTEM PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/third_party/openvr)
set_target_properties(driver_sproutyard_standin PROPERTIES PREFIX "")
if(WIN32)
  target_link_libraries(driver_sproutyard_standin PRIVATE ws2_32)
  set(STANDIN_PLATFORM win64)
elseif(APPLE)
  set(STANDIN_PLATFORM osx32)
else()
  set(STANDIN_PLATFORM linux64)
  find_package(Threads REQUIRED)
  target_link_libraries(driver_sproutyard_standin PRIVATE Threads::Threads)
endif()

# Lay the driver out the way SteamVR wants it: <root>/bin/<platform>/driver_<name>.<ext>.
set(STANDIN_ROOT ${CMAKE_BINARY_DIR}/sproutyard_standin)
add_custom_command(TARGET driver_sproutyard_standin POST_BUILD
  COMMAND ${CMAKE_COMMAND} -E copy_directory ${CMAKE_CURRENT_SOURCE_DIR}/sproutyard_standin ${STANDIN_ROOT}
  COMMAND ${CMAKE_COMMAND} -E make_directory ${STANDIN_ROOT}/bin/${STANDIN_PLATFORM}
  COMMAND ${CMAKE_COMMAND} -E copy $<TARGET_FILE:driver_sproutyard_standin> ${STANDIN_ROOT}/bin/${STANDIN_PLATFORM}/
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/third_party/openvr/LICENSE ${STANDIN_ROOT}/LICENSE-openvr)

# A fake vrserver that loads the built driver the way SteamVR does (Linux and Windows).
add_executable(standin_host test/host.cpp)
target_include_directories(standin_host SYSTEM PRIVATE ${CMAKE_CURRENT_SOURCE_DIR}/third_party/openvr)
if(NOT WIN32)
  target_link_libraries(standin_host PRIVATE ${CMAKE_DL_LIBS} Threads::Threads)
endif()
