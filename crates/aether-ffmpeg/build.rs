//! Compiles the C shim against the system FFmpeg (and optionally libass).
//!
//! Library discovery uses pkg-config. On machines without the -dev packages
//! see `scripts/bootstrap-linux-sysroot.sh`.

use std::env;

const FFMPEG_LIBS: &[(&str, &str)] = &[
    ("libavformat", "61.1"),
    ("libavcodec", "61.3"),
    ("libavutil", "59.8"),
    ("libswscale", "8.1"),
    ("libswresample", "5.1"),
    ("libavfilter", "10.1"),
];

fn main() {
    println!("cargo:rerun-if-changed=shim/aether_shim.c");
    println!("cargo:rerun-if-changed=shim/aether_shim.h");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo::rustc-check-cfg=cfg(aether_libass)");

    let mut build = cc::Build::new();
    build
        .file("shim/aether_shim.c")
        .include("shim")
        .std("c11")
        .warnings(true);

    for (lib, min) in FFMPEG_LIBS {
        let found = pkg_config::Config::new()
            .atleast_version(min)
            .probe(lib)
            .unwrap_or_else(|e| {
                panic!(
                    "FFmpeg library {lib} >= {min} not found via pkg-config: {e}\n\
                     Install the FFmpeg development packages (see docs/BUILD.md)."
                )
            });
        for path in found.include_paths {
            build.include(path);
        }
    }

    if env::var_os("CARGO_FEATURE_LIBASS").is_some() {
        match pkg_config::Config::new()
            .atleast_version("0.15")
            .probe("libass")
        {
            Ok(ass) => {
                for path in ass.include_paths {
                    build.include(path);
                }
                build.define("AE_HAVE_LIBASS", None);
                println!("cargo:rustc-cfg=aether_libass");
            }
            Err(e) => println!("cargo:warning=libass not found ({e}); ASS/SSA rendering disabled"),
        }
    }

    // Newer FFmpeg headers deprecate APIs we still need to support FFmpeg 6/7.
    build.flag_if_supported("-Wno-deprecated-declarations");
    build.compile("aether_shim");
}
