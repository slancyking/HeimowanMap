use cg_core::Cell;
use cg_tasks::{
    folder_name, parse_shared_task, render_share_markdown, TaskBranch, TaskDraft, TaskGuide,
    TaskLibrary, TaskLocalStore, TaskMapRef, TaskSource, TaskStep, TaskTarget, TaskTargetKind,
    TASK_SCHEMA_VERSION,
};

fn target(id: &str, cell: Option<Cell>) -> TaskTarget {
    TaskTarget {
        id: id.into(),
        label: format!("目标 {id}"),
        kind: TaskTargetKind::Npc,
        map: TaskMapRef {
            map_id: Some("bluecg:map/0/59500.dat".into()),
            fallback_path: Some(r"map\0\59500.dat".into()),
            map_name: "盖雷布伦森林".into(),
        },
        cell,
        note: "任务提示".into(),
    }
}

fn draft(title: &str) -> TaskDraft {
    TaskDraft {
        title: title.into(),
        summary: "一棵需要浇水的树。".into(),
        source: TaskSource {
            url: Some("https://example.com/wiki/task".into()),
            title: "WIKI".into(),
            captured_at: Some(10),
            adapter: Some("test:v1".into()),
        },
        steps: vec![
            TaskStep {
                id: "step:one".into(),
                title: "取得道具".into(),
                instruction: "与管理员对话。".into(),
                optional: false,
                targets: vec![target("npc", Some(Cell::new(12, 34)))],
                branches: vec![TaskBranch {
                    id: "branch:one".into(),
                    label: "1a".into(),
                    instruction: "第一晚的选择。".into(),
                    targets: vec![target("branch-target", Some(Cell::new(22, 33)))],
                }],
            },
            TaskStep {
                id: "step:two".into(),
                title: "寻找线索".into(),
                instruction: "位置会随机出现。".into(),
                optional: true,
                targets: vec![target("nearby", None)],
                branches: Vec::new(),
            },
        ],
    }
}

#[test]
fn task_round_trip_preserves_order_candidates_and_bbs_markdown() {
    let guide = draft("树海任务")
        .into_guide("task:1:one".into(), 1, 2)
        .unwrap();
    let json = serde_json::to_string_pretty(&guide).unwrap();
    let decoded: TaskGuide = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, guide);
    assert_eq!(decoded.steps[1].targets[0].cell, None);
    assert_eq!(decoded.steps[0].branches.len(), 1);
    assert_eq!(decoded.steps[0].branches[0].label, "1a");

    let markdown = render_share_markdown(&decoded).unwrap();
    assert!(markdown.contains("```heimowan-task"));
    assert!(markdown.contains("东 12，南 34"));
    assert!(markdown.contains("**1a.** 第一晚的选择。"));
    assert!(!markdown.contains("skipped"));
    let posted =
        format!("复制下面这段到工具：\r\n\u{feff}```markdown\r\n{markdown}\r\n```\r\n欢迎补充");
    assert_eq!(parse_shared_task(&posted).unwrap(), decoded);
}

#[test]
fn shared_task_rejects_multiple_data_blocks_and_unknown_versions() {
    let guide = draft("任务").into_guide("task:1:one".into(), 1, 2).unwrap();
    let markdown = render_share_markdown(&guide).unwrap();
    assert!(parse_shared_task(&format!("{markdown}\n{markdown}")).is_err());
    let json = serde_json::to_string_pretty(&serde_json::json!({
        "format":"heimowan-task", "schema_version":99, "task": guide
    }))
    .unwrap();
    assert!(parse_shared_task(&json).is_err());
}

#[test]
fn task_folders_use_readable_safe_names_and_survive_restart() {
    assert_eq!(folder_name("CON"), "_CON");
    assert_eq!(folder_name("任务:A/B?"), "任务_A_B_");
    assert_eq!(folder_name(" ... "), "task");
    let temp = tempfile::tempdir().unwrap();
    let mut library = TaskLibrary::load(temp.path());
    let first = library.save_new(draft("树海任务"), 100).unwrap();
    let second = library.save_new(draft("树海任务"), 101).unwrap();
    assert_ne!(first.id, second.id);
    assert!(library.folder_for(&first.id).unwrap().ends_with("树海任务"));
    assert!(library
        .folder_for(&second.id)
        .unwrap()
        .ends_with("树海任务 (2)"));
    assert!(library
        .folder_for(&first.id)
        .unwrap()
        .join("share.md")
        .is_file());

    let reloaded = TaskLibrary::load(temp.path());
    assert_eq!(reloaded.guides().count(), 2);
    assert_eq!(reloaded.get(&first.id).unwrap().steps.len(), 2);
    let root = reloaded.root();
    assert_eq!(
        TaskLocalStore::load(root).progress_for(&first.id, "default"),
        None
    );
}

#[test]
fn renaming_moves_the_folder_and_corrupt_neighbor_does_not_hide_good_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let mut library = TaskLibrary::load(temp.path());
    let mut guide = library.save_new(draft("旧任务名"), 100).unwrap();
    guide.title = "新任务名".into();
    guide.updated_at = 101;
    let saved = library.save_existing(guide.clone()).unwrap();
    assert!(saved.folder.ends_with("新任务名"));
    assert!(!temp.path().join("旧任务名").exists());
    let broken = temp.path().join("损坏任务");
    std::fs::create_dir(&broken).unwrap();
    std::fs::write(broken.join("task.json"), "{bad").unwrap();
    let reloaded = TaskLibrary::load(temp.path());
    assert!(reloaded.get(&guide.id).is_some());
    assert_eq!(reloaded.issues().len(), 1);
    assert_eq!(reloaded.issues()[0].folder, "损坏任务");
}

#[test]
fn progress_is_independent_of_task_content_and_supports_restart() {
    let temp = tempfile::tempdir().unwrap();
    let mut library = TaskLibrary::load(temp.path().join("library"));
    let guide = library.save_new(draft("任务 A"), 100).unwrap();
    let local_dir = temp.path().join("local");
    let mut local = TaskLocalStore::load(&local_dir);
    local.complete(&guide, "default", "step:one", 110).unwrap();
    local.complete(&guide, "other", "step:one", 111).unwrap();
    assert!(local.skip(&guide, "default", "step:one", 112).is_err());
    local.skip(&guide, "default", "step:two", 113).unwrap();
    local.pin(&guide.id, true, 114).unwrap();
    let reloaded = TaskLocalStore::load(&local_dir);
    assert!(reloaded
        .progress_for(&guide.id, "default")
        .unwrap()
        .done
        .contains("step:one"));
    assert!(reloaded
        .progress_for(&guide.id, "default")
        .unwrap()
        .skipped
        .contains("step:two"));
    assert!(reloaded.progress_for(&guide.id, "other").is_some());
    assert_eq!(
        reloaded.workspace().expanded.as_deref(),
        Some(guide.id.as_str())
    );
    let task_text =
        std::fs::read_to_string(library.folder_for(&guide.id).unwrap().join("task.json")).unwrap();
    assert!(!task_text.contains("step:one\" : true") && !task_text.contains("done"));

    local.restart(&guide.id, "default", 120).unwrap();
    assert!(local.progress_for(&guide.id, "default").is_none());
    assert!(local.progress_for(&guide.id, "other").is_some());
}

#[test]
fn validation_rejects_duplicate_ids_bad_urls_and_future_schema() {
    let mut value = draft("任务");
    value.source.url = Some("file:///secret".into());
    assert!(value.validate_and_normalize().is_err());
    let mut guide = draft("任务").into_guide("task:1:one".into(), 1, 1).unwrap();
    guide.schema_version = TASK_SCHEMA_VERSION + 1;
    assert!(guide.validate_and_normalize().is_err());
    let mut duplicate = draft("任务");
    duplicate.steps[1].id = "step:one".into();
    assert!(duplicate.validate_and_normalize().is_err());
}
