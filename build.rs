use std::env;
use std::path::PathBuf;

// The libraries that scripts/build-ffmpeg.ps1 makes: FFmpeg, then those that it uses itself.
const LIBRARIES: [&str; 10] = [
    "avfilter",
    "avformat",
    "avcodec",
    "swscale",
    "swresample",
    "avutil",
    "dav1d",
    "zs",
    "bz2",
    "lzma",
];

// The parts of Windows that FFmpeg uses.
const SYSTEM: [&str; 3] = ["bcrypt", "ole32", "user32"];

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ffmpeg = root.join("third_party/ffmpeg-static");
    assert!(
        ffmpeg.join("lib").is_dir(),
        "FFmpeg is missing. Run scripts/build-ffmpeg.ps1 first."
    );

    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=third_party/ffmpeg-static");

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

    println!(
        "cargo:rustc-link-search=native={}",
        ffmpeg.join("lib").display()
    );

    for library in LIBRARIES {
        // Not bundled: every program links them itself, instead of a copy in our own library.
        println!("cargo:rustc-link-lib=static:-bundle={library}");
    }

    for library in SYSTEM {
        println!("cargo:rustc-link-lib={library}");
    }
}
