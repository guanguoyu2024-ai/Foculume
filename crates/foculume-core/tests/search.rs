use foculume_core::*;
use std::{fs, path::PathBuf};

#[test]
fn files_respect_scope_and_deduplicate_overlapping_roots() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in [
        "a.md",
        "src/b.rs",
        "src/deep/c",
        "node_modules/x",
        ".git/config",
        "target/binary",
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let mut scope = Scope {
        roots: vec![root.into(), root.into()],
        depth: 2,
        limit: 30,
    };
    let files = scope.files();
    assert_eq!(files.len(), 2);
    assert!(
        files
            .iter()
            .all(|i| i.kind == Kind::File && matches!(i.title.as_str(), "a.md" | "b.rs"))
    );
    scope.limit = 1;
    assert_eq!(scope.files().len(), 1);
}
#[test]
fn start_menu_prefers_user_shortcuts_and_ignores_unrelated_files() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user");
    let public = dir.path().join("public");
    fs::create_dir(&user).unwrap();
    fs::create_dir(&public).unwrap();
    for name in [
        "user/Editor.LNK",
        "public/editor.lnk",
        "public/Viewer.exe",
        "public/notes.txt",
    ] {
        fs::write(dir.path().join(name), "").unwrap();
    }
    let apps = Platform::Windows.apps(&[user.clone(), public]);
    assert_eq!(apps.len(), 2);
    assert!(apps.iter().any(|i| i.kind == Kind::App
        && i.title == "Editor"
        && i.launch_target == foculume_core::LaunchTarget::Path(user.join("Editor.LNK"))));
}
#[test]
fn mac_bundles_are_leaf_nodes() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("Utilities/Editor.app/Contents/Helper.app")).unwrap();
    let apps = Platform::Mac.apps(&[dir.path().into()]);
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].title, "Editor");
}
#[test]
fn xdg_user_masks_system_and_actions_do_not_override_names() {
    let dir = tempfile::tempdir().unwrap();
    let roots = [dir.path().join("user"), dir.path().join("system")];
    for root in &roots {
        fs::create_dir(root).unwrap();
    }
    for (i, name, fields) in [
        (0, "skip", "Hidden=true"),
        (1, "skip", "Type=Application\nName=Old\nExec=old"),
        (
            1,
            "tool",
            "Name=Editor\nType=Application\nExec=editor %F\n[Desktop Action New]\nName=New",
        ),
        (
            0,
            "hidden",
            "Type=Application\nName=Internal\nNoDisplay=true\nExec=a",
        ),
        (0, "bad", "Type=Link\nName=Site"),
    ] {
        fs::write(
            roots[i].join(format!("{name}.desktop")),
            format!("[Desktop Entry]\n{fields}"),
        )
        .unwrap();
    }
    let apps = Platform::Linux.apps(&roots);
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].title, "Editor");
    assert_eq!(
        apps[0].launch_target,
        foculume_core::LaunchTarget::Path(roots[1].join("tool.desktop"))
    );
}
fn item(kind: Kind, title: &str, path: &str) -> SearchItem {
    SearchItem::new(kind, title.into(), PathBuf::from(path))
}

#[test]
fn weighted_titles_beat_path_and_results_are_bounded() {
    let index = Index::new(vec![
        item(Kind::File, "notes", "/editor/notes"),
        item(Kind::File, "Editor", "/tmp/Editor"),
        item(Kind::App, "Editor", "/apps/editor"),
        item(Kind::App, "Text Editor", "/apps/text"),
    ]);
    let hits = index.search("EdI", 3);
    assert_eq!(
        hits.iter().map(|i| i.subtitle.as_str()).collect::<Vec<_>>(),
        ["/apps/editor", "/tmp/Editor", "/apps/text"]
    );
    assert_eq!(index.search("edtr", 20).len(), 4);
    assert_eq!(index.search("tmp", 20)[0].title, "Editor");
    assert!(index.search("", 0).is_empty());
    assert!(index.search("absent", 20).is_empty());
}
#[test]
fn readers_see_complete_snapshots_across_background_rebuild() {
    let index = Index::new(vec![item(Kind::File, "old", "old")]);
    let reader = index.clone();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let writer = barrier.clone();
    let job = std::thread::spawn(move || {
        index.rebuild(|| {
            // 先确认写线程已进入构建，再等读线程读完旧快照才允许发布。
            writer.wait();
            writer.wait();
            (0..30)
                .map(|i| item(Kind::File, "new", &i.to_string()))
                .collect()
        })
    });
    barrier.wait();
    let during = reader.top("");
    barrier.wait();
    assert_eq!(during[0].title, "old");
    job.join().unwrap();
    assert_eq!(reader.top("").len(), 20);
    assert_eq!(reader.search("new", 50).len(), 30);
    assert!(reader.top("old").is_empty());
}
#[test]
fn launcher_keeps_targets_intact_and_returns_os_errors() {
    use std::io;
    let shortcut = item(Kind::App, "Tool", r"C:\A & B\工具 1.lnk");
    let failure = launch_with(&shortcut, |action| {
        assert_eq!(
            action,
            OpenAction::Default(PathBuf::from(r"C:\A & B\工具 1.lnk"))
        );
        Err(io::ErrorKind::PermissionDenied.into())
    });
    assert_eq!(failure.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    for (kind, expected) in [
        (Kind::App, OpenAction::Desktop("/apps/x.desktop".into())),
        (Kind::File, OpenAction::Default("/apps/x.desktop".into())),
    ] {
        launch_with(&item(kind, "x", "/apps/x.desktop"), |action| {
            assert_eq!(action, expected);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(
        SystemLauncher
            .launch(&item(Kind::File, "gone", "missing-no-file-here"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
}
#[test]
fn system_index_combines_configured_apps_and_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Editor.lnk"), "").unwrap();
    fs::write(dir.path().join("notes.md"), "").unwrap();
    let scope = Scope {
        roots: vec![dir.path().into()],
        ..Scope::default()
    };
    let index = Index::scan(Platform::Windows, &scope.roots, &scope);
    // 临时目录名也可能模糊命中，只统计目标路径的重复项。
    assert_eq!(
        index
            .top("editor")
            .iter()
            .filter(|i| i.id == dir.path().join("Editor.lnk"))
            .count(),
        1
    );
    assert_eq!(index.top("editor")[0].kind, Kind::App);
    assert_eq!(index.top("notes")[0].kind, Kind::File);
}

#[test]
fn large_index_finds_chinese_and_fuzzy_titles() {
    let index = Index::new(
        (0..50_000)
            .map(|n| {
                let title = format!("文档-Project-{n:05}.md");
                item(Kind::File, &title, &format!("D:/Documents/{title}"))
            })
            .collect(),
    );
    for query in ["文档", "prjt", "Documents", "49999"] {
        let start = std::time::Instant::now();
        let hits = index.top(query);
        eprintln!("{query} {:?}", start.elapsed());
        assert_eq!(hits.len(), if query == "49999" { 1 } else { 20 });
    }
}

#[test]
fn start_menu_keeps_same_titles_from_distinct_vendors() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "user/Alpha/Editor.lnk",
        "public/ALPHA/EDITOR.LNK",
        "public/Beta/Editor.lnk",
    ] {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let apps = Platform::Windows.apps(&[dir.path().join("user"), dir.path().join("public")]);
    assert_eq!(apps.len(), 2);
    for name in ["user/Alpha/Editor.lnk", "public/Beta/Editor.lnk"] {
        assert!(
            apps.iter().any(
                |i| i.launch_target == foculume_core::LaunchTarget::Path(dir.path().join(name))
            )
        );
    }
}

#[test]
fn mixed_case_desktop_entry_is_discovered_and_launched_consistently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tool.Desktop");
    fs::write(
        &path,
        "[Desktop Entry]\nName=Tool\nType=Application\nExec=tool",
    )
    .unwrap();
    let apps = Platform::Linux.apps(&[dir.path().into()]);
    assert_eq!(apps.len(), 1);
    launch_with(&apps[0], |action| {
        assert_eq!(action, OpenAction::Desktop(path));
        Ok(())
    })
    .unwrap();
}
