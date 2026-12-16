use lxhub_core::{APP_NAME, APP_ID};

fn main() {
    println!("{APP_NAME} CLI ({APP_ID}) v{}", env!("CARGO_PKG_VERSION"));
}
