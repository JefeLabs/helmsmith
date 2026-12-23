//! Builds the store again when a migration is added or changed: the store
//! embeds its migrations at compile time, and the compiler does not see
//! those files.

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed=migrations_cache");
}
