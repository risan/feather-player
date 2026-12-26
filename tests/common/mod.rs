// Each test program uses its own part of this.
#![allow(dead_code)]

pub mod pipe;

use std::path::PathBuf;

pub fn media(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("media")
        .join(name);
    assert!(
        path.is_file(),
        "{name} is missing: run scripts/make-media.sh"
    );

    path
}
