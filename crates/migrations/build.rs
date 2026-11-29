//! Recompile la crate quand un fichier de migration apparaît ou disparaît :
//! `sqlx::migrate!` ne suit que les fichiers qu'il a déjà lus.

fn main() {
    println!("cargo:rerun-if-changed=sqlite");
    println!("cargo:rerun-if-changed=postgres");
}
