# The release branch of FFmpeg 9.1, 69 fixes after the release.
vcpkg_from_github(
    OUT_SOURCE_PATH SOURCE_PATH
    REPO FFmpeg/FFmpeg
    REF 8cae55430ea92043a11c43772bb6b8c47d2a6fde
    SHA512 9e4b5661731b970335079b8a3b1c980681786bd66d655b6460319dfc527afbcb86d262f990ec78bb7e737057b6bc6a7c1b0abda07bf30095c66b1b0f52e5719d
)

vcpkg_find_acquire_program(NASM)
vcpkg_find_acquire_program(PKGCONFIG)
vcpkg_acquire_msys(MSYS_ROOT)
find_program(COMPILER cl REQUIRED)

# The compiler comes first: MSYS2 has a link.exe that is not the linker.
cmake_path(GET COMPILER PARENT_PATH COMPILER_DIR)
cmake_path(GET NASM PARENT_PATH NASM_DIR)
vcpkg_add_to_path(PREPEND "${COMPILER_DIR}" "${MSYS_ROOT}/usr/bin" "${NASM_DIR}")
set(ENV{PKG_CONFIG} "${PKGCONFIG}")
set(ENV{PKG_CONFIG_PATH} "${CURRENT_INSTALLED_DIR}/lib/pkgconfig")

set(BUILD_DIR "${CURRENT_BUILDTREES_DIR}/${TARGET_TRIPLET}-rel")
file(REMOVE_RECURSE "${BUILD_DIR}")
file(MAKE_DIRECTORY "${BUILD_DIR}")

vcpkg_execute_required_process(
    COMMAND "${MSYS_ROOT}/usr/bin/bash.exe" "${CMAKE_CURRENT_LIST_DIR}/build.sh"
        "${SOURCE_PATH}" "${CURRENT_PACKAGES_DIR}" "${CURRENT_INSTALLED_DIR}" "${VCPKG_CONCURRENCY}"
    WORKING_DIRECTORY "${BUILD_DIR}"
    LOGNAME "build-${TARGET_TRIPLET}-rel"
)

vcpkg_fixup_pkgconfig()
vcpkg_install_copyright(FILE_LIST "${SOURCE_PATH}/LICENSE.md" "${SOURCE_PATH}/COPYING.LGPLv2.1")
