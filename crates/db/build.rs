use std::env;
use std::path::Path;

// `sqlx::migrate!` embeds the migrations, and the query macros read
// `SQLX_OFFLINE`, `DATABASE_URL` and the offline data in `.sqlx/`, at compile
// time. On stable Rust the macros can't tell Cargo about any of these, so the
// build script does: changing them recompiles this crate. Values that the
// macros read from `.env` are still not tracked.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-env-changed=SQLX_OFFLINE");
    println!("cargo:rerun-if-env-changed=DATABASE_URL");

    // Cargo scans a directory's contents for changes. A path that doesn't
    // exist would rerun this script on every build, so `.sqlx/` is only
    // watched once it exists.
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR").expect("set by Cargo");
    let offline_dir = Path::new(&manifest_dir).join("../../.sqlx");
    if offline_dir.is_dir() {
        println!("cargo:rerun-if-changed={}", offline_dir.display());
    }
}
