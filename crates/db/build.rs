// `sqlx::migrate!` embeds the migrations, and the query macros read
// `SQLX_OFFLINE` and `DATABASE_URL`, at compile time. On stable Rust the macros
// can't tell Cargo about either, so the build script does: changing the
// migrations or these variables in the environment recompiles this crate.
// Values that the macros read from `.env` are still not tracked.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-env-changed=SQLX_OFFLINE");
    println!("cargo:rerun-if-env-changed=DATABASE_URL");
}
