# vcpkg's own port, with a newer version of dav1d than vcpkg has.
vcpkg_from_github(
    OUT_SOURCE_PATH SOURCE_PATH
    REPO videolan/dav1d
    REF "${VERSION}"
    SHA512 bde9a178955a5f7dac61af560ebd74eb838ae53821e7f6d4baaca76ea467db89e5306871aebfb092d90003593dcfe89dc0de5fe4742918fa15b04d9b27b16034
)

vcpkg_find_acquire_program(NASM)
cmake_path(GET NASM PARENT_PATH NASM_DIR)
vcpkg_add_to_path("${NASM_DIR}")

vcpkg_configure_meson(
    SOURCE_PATH "${SOURCE_PATH}"
    OPTIONS
        --default-library=static
        -Denable_tests=false
        -Denable_tools=false
)

vcpkg_install_meson()
vcpkg_fixup_pkgconfig()
vcpkg_install_copyright(FILE_LIST "${SOURCE_PATH}/COPYING" "${SOURCE_PATH}/src/ext/x86/x86inc.asm")
