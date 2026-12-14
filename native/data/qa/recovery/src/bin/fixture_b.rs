#![forbid(unsafe_code)]
#[path = "../boot.rs"]
mod fixture;
fn main() {
    fixture::boot("5.0.2-qa-b")
}
