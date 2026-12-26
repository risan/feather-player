use std::fs;
use std::path::{Path, PathBuf};
use std::{env, process::Command};

// The FFmpeg libraries that the player uses. Their DLL names carry a version number.
// avfilter is only for other speeds than 1, and is loaded then.
const LIBRARIES: [&str; 6] = [
    "avfilter",
    "avformat",
    "avcodec",
    "avutil",
    "swresample",
    "swscale",
];

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ffmpeg = root.join("third_party/ffmpeg");
    assert!(
        ffmpeg.join("include").is_dir(),
        "FFmpeg is missing. Run scripts/get-ffmpeg.ps1 first."
    );

    // Cargo looks into directories, so these cover the headers, definitions and DLLs of FFmpeg.
    for input in ["native", "include", "lib", "bin"] {
        let path = match input {
            "native" => root.join(input),
            _ => ffmpeg.join(input),
        };
        println!("cargo:rerun-if-changed={}", path.display());
    }

    cc::Build::new()
        .file("native/media.c")
        // FFmpeg's headers have warnings of their own.
        .flag(format!("/external:I{}", ffmpeg.join("include").display()))
        .flag("/external:W0")
        .std("c17")
        .warnings(true)
        // An undeclared function would silently return an int and cut a pointer in half.
        .warnings_into_errors(true)
        .compile("media");

    // Loading FFmpeg only when a file is opened keeps it out of the start time and of the memory
    // of an empty window.
    println!("cargo:rustc-link-lib=delayimp");
    // Only the process that looks for updates needs it.
    println!("cargo:rustc-link-arg=/DELAYLOAD:winhttp.dll");
    // A test that decodes nothing imports nothing from FFmpeg.
    println!("cargo:rustc-link-arg=/IGNORE:4199");

    // The DLLs go next to feather-player.exe, and into OUT_DIR, which Cargo puts on the PATH of its tests.
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let profile = out
        .ancestors()
        .find(|path| path.ends_with("build"))
        .and_then(Path::parent)
        .unwrap();
    println!("cargo:rustc-link-search=native={}", out.display());

    for library in LIBRARIES {
        let name = dll_of(&ffmpeg, library);
        import_library(&ffmpeg, &out, library, &name);
        println!("cargo:rustc-link-lib={library}");
        println!("cargo:rustc-link-arg=/DELAYLOAD:{name}");

        let source = ffmpeg.join("bin").join(&name);

        for directory in [profile, out.as_path()] {
            let target = directory.join(&name);

            // A running player locks its DLLs, so only copy one that changed.
            if fs::read(&target).ok() != fs::read(&source).ok() {
                fs::copy(&source, &target).unwrap();
            }
        }
    }
}

/// The file name of a library's DLL, such as avcodec-63.dll.
fn dll_of(ffmpeg: &Path, library: &str) -> String {
    fs::read_dir(ffmpeg.join("bin"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .find(|name| name.starts_with(&format!("{library}-")) && name.ends_with(".dll"))
        .unwrap_or_else(|| panic!("no DLL for {library}"))
}

/// Makes an import library that the linker can load late. It cannot do that with the ones that come
/// with the download.
fn import_library(ffmpeg: &Path, out: &Path, library: &str, dll: &str) {
    let definitions = ffmpeg.join("lib").join(dll.replace(".dll", ".def"));
    let mut tool: Command =
        cc::windows_registry::find(&env::var("TARGET").unwrap(), "lib.exe").expect("lib.exe");
    let status = tool
        .arg("/nologo")
        .arg("/machine:x64")
        .arg(format!("/def:{}", definitions.display()))
        .arg(format!("/name:{dll}"))
        .arg(format!(
            "/out:{}",
            out.join(format!("{library}.lib")).display()
        ))
        .status()
        .unwrap();
    assert!(status.success(), "lib.exe failed for {library}");
}
