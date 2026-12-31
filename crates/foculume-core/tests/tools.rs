use foculume_core::*;
use std::path::Path;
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
    let mut recovered = Usage::load(path.clone());
    assert_eq!(recovered.score(&b.id, 100), 0);
    recovered.record(&a.id, 100).unwrap();
    assert_eq!(Usage::load(path).score(&a.id, 100), 1_000_000);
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

#[cfg(any(unix, windows))]
#[test]
fn non_unicode_launch_does_not_poison_existing_or_future_records() {
    use std::ffi::OsString;
    #[cfg(unix)]
    let invalid = {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(vec![0xff])
    };
    #[cfg(windows)]
    let invalid = {
        use std::os::windows::ffi::OsStringExt;
        OsString::from_wide(&[0xd800])
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    std::fs::write(&path, br#"{"old":[2,100]}"#).unwrap();
    let mut usage = Usage::load(path.clone());
    usage.record(Path::new(&invalid), 100).unwrap();
    assert!(usage.score(Path::new(&invalid), 100) > 0);
    usage.record(Path::new("new"), 100).unwrap();
    assert!(usage.score(Path::new(&invalid), 100) > 0);
    let loaded = Usage::load(path);
    assert_eq!(loaded.score(Path::new("new"), 100), 1_000_000);
    assert_eq!(loaded.score(Path::new("old"), 100), 2_000_000);
}

#[test]
fn recording_replaces_the_file_without_mutating_an_existing_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let snapshot = dir.path().join("snapshot");
    std::fs::write(&path, b"{}").unwrap();
    std::fs::hard_link(&path, &snapshot).unwrap();
    Usage::load(path)
        .record(std::path::Path::new("first"), 100)
        .unwrap();
    assert_eq!(std::fs::read(snapshot).unwrap(), b"{}");
}

#[cfg(windows)]
#[test]
fn usage_reloads_after_sharing_violation_at_startup() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    Usage::load(path.clone())
        .record(Path::new("a"), 100)
        .unwrap();
    let exclusive = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap_err().raw_os_error(), Some(32));
    let mut second = Usage::load(path.clone());
    drop(exclusive);
    second.record(Path::new("b"), 100).unwrap();
    let saved = Usage::load(path);
    assert_eq!(saved.score(Path::new("a"), 100), 1_000_000);
    assert_eq!(saved.score(Path::new("b"), 100), 1_000_000);
}

#[cfg(windows)]
#[test]
fn usage_read_error_prevents_replacement_even_when_delete_is_shared() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let mut writer = Usage::load(path.clone());
    std::fs::write(&path, br#"{"old":[2,100]}"#).unwrap();
    // 只允许删除和改名，确保失败来自锁内重读，而非替换碰巧也被阻止。
    let guard = std::fs::File::options()
        .read(true)
        .share_mode(4)
        .open(&path)
        .unwrap();
    assert_eq!(
        writer
            .record(Path::new("new"), 100)
            .unwrap_err()
            .raw_os_error(),
        Some(32)
    );
    drop(guard);
    assert_eq!(std::fs::read(&path).unwrap(), br#"{"old":[2,100]}"#);
    writer.record(Path::new("next"), 100).unwrap();
    let reloaded = Usage::load(path);
    assert_eq!(reloaded.score(Path::new("old"), 100), 2_000_000);
    assert_eq!(reloaded.score(Path::new("new"), 100), 1_000_000);
    assert_eq!(reloaded.score(Path::new("next"), 100), 1_000_000);
}

#[test]
fn usage_stale_snapshots_merge_each_launch_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let mut first = Usage::load(path.clone());
    let mut second = Usage::load(path.clone());
    first.record(Path::new("a"), 100).unwrap();
    second.record(Path::new("b"), 100).unwrap();
    assert_eq!(
        Usage::load(path.clone()).score(Path::new("a"), 100),
        1_000_000
    );
    first.record(Path::new("b"), 200).unwrap();
    second.record(Path::new("b"), 100).unwrap();
    let saved = Usage::load(path);
    assert_eq!(saved.score(Path::new("a"), 100), 1_000_000);
    assert_eq!(saved.score(Path::new("b"), 200), 3_000_000);
}

#[test]
fn usage_failed_read_is_retried_without_replaying_committed_counts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let mut writer = Usage::load(path.clone());
    writer.record(Path::new("shared"), 100).unwrap();
    // 目录占位可跨平台稳定触发读取错误，不能按空文件覆盖。
    let saved = dir.path().join("original");
    std::fs::rename(&path, &saved).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(writer.record(Path::new("shared"), 200).is_err());
    assert_eq!(writer.score(Path::new("shared"), 200), 2_000_000);
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&saved, &path).unwrap();
    Usage::load(path.clone())
        .record(Path::new("other"), 200)
        .unwrap();
    writer.record(Path::new("shared"), 200).unwrap();
    writer.record(Path::new("next"), 200).unwrap();
    let loaded = Usage::load(path);
    assert_eq!(loaded.score(Path::new("other"), 200), 1_000_000);
    assert_eq!(loaded.score(Path::new("shared"), 200), 3_000_000);
    assert_eq!(loaded.score(Path::new("next"), 200), 1_000_000);
}

#[test]
fn usage_parallel_writers_preserve_shared_and_distinct_keys() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let start = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for name in ["a", "b", "c", "d"] {
            let mut writer = Usage::load(path.clone());
            let start = &start;
            scope.spawn(move || {
                start.wait();
                writer.record(Path::new(name), 100).unwrap();
                writer.record(Path::new("shared"), 100).unwrap();
            });
        }
    });
    let saved = Usage::load(path);
    assert_eq!(saved.score(Path::new("shared"), 100), 4_000_000);
    for name in ["a", "b", "c", "d"] {
        assert_eq!(saved.score(Path::new(name), 100), 1_000_000);
    }
}

#[test]
fn usage_writers_across_processes() {
    const TARGET: &str = "FOCULUME_TEST_USAGE_DIR";
    if let Some(dir) = std::env::var_os(TARGET) {
        let mut writer = Usage::load(Path::new(&dir).join("usage.json"));
        for _ in 0..5 {
            writer.record(Path::new("shared"), 100).unwrap();
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut children: Vec<_> = (0..3)
        .map(|_| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "usage_writers_across_processes"])
                .env(TARGET, dir.path())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    let saved = Usage::load(dir.path().join("usage.json"));
    assert_eq!(saved.score(Path::new("shared"), 100), 15_000_000);
}

#[test]
fn usage_search_snapshot_stays_in_memory_and_does_not_replay_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let mut writer = Usage::load(path.clone());
    writer.record(Path::new("a"), 100).unwrap();
    let mut snapshot = writer.snapshot();
    writer.record(Path::new("a"), 100).unwrap();
    assert_eq!(snapshot.score(Path::new("a"), 100), 1_000_000);
    snapshot.record(Path::new("b"), 100).unwrap();
    assert_eq!(Usage::load(path).score(Path::new("b"), 100), 0);
}
