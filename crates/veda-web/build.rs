//! Rebuild trigger for embedded Laravel Rust migrations and Jinja views.

fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
    println!("cargo::rerun-if-changed=resources/views");
}
