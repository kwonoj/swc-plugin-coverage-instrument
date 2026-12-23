/// Create compile-time constant values for the coverage schema key & its value (magic-value)
fn main() {
    let magic_key = "_coverageSchema";
    // Must be the same as MAGIC_VALUE in istanbul-lib-instrument, sha1("istanbul-lib-instrument@4").
    // Its readInitialCoverage ignores coverage data with any other value.
    // https://github.com/istanbuljs/istanbuljs/blob/main/packages/istanbul-lib-instrument/src/constants.js
    let magic_value = "1a1c01bbd47fc00a2c39e90264f33305004495a9";

    let out_dir = std::env::var_os("OUT_DIR").unwrap();
    let path = std::path::Path::new(&out_dir).join("constants.rs");

    std::fs::write(
        &path,
        format!(
            r#"pub static COVERAGE_MAGIC_KEY: &'static str = "{}";
pub static COVERAGE_MAGIC_VALUE: &'static str = "{}";"#,
            magic_key, magic_value
        ),
    )
    .unwrap();

    let out_dir = std::env::var_os("CARGO_MANIFEST_DIR").unwrap();
    let path = std::path::PathBuf::from(&out_dir)
        .join("../../spec/util/")
        .join("constants.ts");

    let _ = std::fs::write(
        &path,
        format!(
            r#"const COVERAGE_MAGIC_KEY = "{}";
const COVERAGE_MAGIC_VALUE = "{}";

export {{
  COVERAGE_MAGIC_KEY,
  COVERAGE_MAGIC_VALUE
}}"#,
            magic_key, magic_value
        ),
    );
}
