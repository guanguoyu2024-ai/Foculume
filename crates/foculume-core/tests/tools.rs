use foculume_core::*;
#[test]
fn calculator_respects_precedence_and_rejects_invalid_input() {
    for (q, v) in [
        ("24*24", "576"),
        ("-2^2+3*(.5+1)", "0.5"),
        ("2^3^2", "512"),
        (
            "sqrt(9)+abs(-2)+round(1.6)+sin(pi/2)+cos(0)+log(100)+10%3",
            "12",
        ),
        ("0.1+0.2", "0.3"),
        ("2^-2", "0.25"),
    ] {
        assert_eq!(calculate(q).as_deref(), Some(v), "{q}");
    }
    for q in [
        "123",
        "-123",
        "(1)",
        "1/0",
        "2%0",
        "10^900",
        "sqrt(-1)",
        "1+",
        "pi.txt",
        "2..2+1",
        "log(0)",
        &"-".repeat(2000),
    ] {
        assert_eq!(calculate(q), None, "{q}");
    }
}
#[test]
fn history_deduplicates_limits_and_preserves_multiline_text() {
    let mut h = History::default();
    for n in 0..101 {
        h.push(&n.to_string());
    }
    h.push("  ");
    h.push(&"x".repeat(65537));
    h.push("99");
    assert_eq!(h.search("").len(), 100);
    assert_eq!(h.search("")[0], "99");
    assert!(!h.search("").contains(&"0"));
    h.push("中\nText");
    assert_eq!(h.search("tex"), ["中\nText"]);
    assert_eq!(preview("中\nText"), "中 Text");
    assert_eq!(preview(&"中".repeat(200)).chars().count(), 80);
}
#[test]
fn ranking_and_unicode_highlights_survive_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage");
    let a = SearchItem::new(Kind::App, "Alpha".into(), "a".into());
    let b = SearchItem::new(Kind::File, "中👩‍💻文".into(), "b".into());
    let index = Index::new(vec![a.clone(), b.clone()]);
    let mut usage = Usage::load(path.clone());
    assert_eq!(usage.score(&b.id, 100), 0);
    assert!(index.ranked("b", 20, &usage, 100)[0].1.is_empty());
    usage.record(&b.id, 100).unwrap();
    usage.record(&b.id, 100).unwrap();
    usage.record(&a.id, 100).unwrap();
    let usage = Usage::load(path.clone());
    assert!(usage.score(&b.id, 100) > usage.score(&a.id, 100));
    assert!(usage.score(&b.id, 100) > usage.score(&b.id, 900000));
    assert_eq!(index.ranked("", 20, &usage, 100)[0].0.id, b.id);
    assert_eq!(
        index.ranked("中👩‍💻文", 20, &usage, 100)[0].1,
        [0..3, 3..14, 14..17]
    );
    std::fs::write(&path, "{").unwrap();
    assert_eq!(Usage::load(path).score(&b.id, 100), 0);
}
#[test]
fn reveal_preserves_paths_as_distinct_arguments() {
    let path = std::path::Path::new("dir/a b");
    for (platform, name, args) in [
        (
            Platform::Windows,
            "explorer.exe",
            vec!["/select,", "dir/a b"],
        ),
        (Platform::Mac, "open", vec!["-R", "dir/a b"]),
        (Platform::Linux, "xdg-open", vec!["dir"]),
    ] {
        let cmd = reveal_command(platform, path).unwrap();
        assert_eq!(cmd.get_program(), name);
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), args);
    }
}
