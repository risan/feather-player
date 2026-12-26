# The release branch of FFmpeg 9.1, 60 fixes after the release.
vcpkg_from_github(
    OUT_SOURCE_PATH SOURCE_PATH
    REPO FFmpeg/FFmpeg
    REF 6e8d12083321657c87c12cb0312bc865005d3683
    SHA512 a922595f2eca101a41956e477a657f3a2d13e5512fc1ff231f4da86718d5c9b4ce7e3b4a8a9201b7c579b4595948c686d2397185e5afc82aa69dbdf2e6757e03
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
