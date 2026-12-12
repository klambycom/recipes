// `sqlx::migrate!` embeds the migrations at compile time, but on stable Rust it
// can't tell Cargo to rebuild when they change.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
