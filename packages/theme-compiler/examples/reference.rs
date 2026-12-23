fn main() {
    let reference = lyrics_theme::describe::guide::generate();
    std::fs::write(
        "dist/reference.json",
        serde_json::to_vec(&reference).unwrap(),
    )
    .unwrap();
}
