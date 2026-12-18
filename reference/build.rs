// SPDX-License-Identifier: LGPL-2.0-or-later
use std::path::Path;

fn main() {
    let rev = include_str!("REVISION").trim();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(".reference")
        .join(rev);
    for name in [
        "trace.sed",
        "bitstream_trace.inc",
        "quant_trace.inc",
        "analysis.sed",
        "psy_trace.inc",
    ] {
        let installed = dir.join(name);
        println!("cargo:rerun-if-changed={name}");
        println!("cargo:rerun-if-changed={}", installed.display());
        assert!(
            std::fs::read(installed).ok() == Some(std::fs::read(name).unwrap()),
            "Missing or stale tracing CLI. Run ./scripts/setup-reference.sh first."
        );
    }
    for name in ["libflame_reference.a", "lame", "trace"] {
        let file = dir.join(name);
        assert!(
            file.is_file(),
            "Missing {}. Run ./scripts/setup-reference.sh first.",
            file.display()
        );
        println!("cargo:rerun-if-changed={}", file.display());
    }
    println!("cargo:rerun-if-changed=REVISION");
    println!(
        "cargo:rustc-env=FLAME_TRACE={}",
        dir.join("trace").display()
    );
    println!("cargo:rustc-env=FLAME_CLI={}", dir.join("lame").display());
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=flame_reference");
    println!("cargo:rustc-link-lib=m");
}
