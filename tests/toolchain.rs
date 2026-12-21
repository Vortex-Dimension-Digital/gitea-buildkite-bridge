//! mise brings Rust on developers' machines and in CI; rustup reads rust-toolchain.toml in the
//! image's build. Both have to pin the same toolchain.

#[test]
fn mise_and_rust_toolchain_pin_the_same_rust() {
    let channel = include_str!("../rust-toolchain.toml")
        .lines()
        .find_map(|line| line.strip_prefix("channel = "))
        .expect("rust-toolchain.toml names a channel");
    let pinned_by_mise = format!("rust = {{ version = {channel},");
    assert!(
        include_str!("../mise.toml")
            .lines()
            .any(|line| line.starts_with(&pinned_by_mise)),
        "mise.toml should pin Rust {channel}, as rust-toolchain.toml does"
    );
}
