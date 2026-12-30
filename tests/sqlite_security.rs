#[test]
fn bundled_sqlite_meets_rustsec_2026_0459_floor() {
    assert!(
        rusqlite::version_number() >= 3_054_000,
        "bundled SQLite must include the upstream memory disclosure fix"
    );
}
