//! Smart sort in the window: one switch puts the changes in the order the code runs.

use super::*;
use crate::app::board::{CHANGES, Row};
use crate::settings::Settings;

const FILES: [(&str, &str); 5] = [
    ("src/a.repository.ts", "export class ARepository {\n  save() {}\n}\n"),
    (
        "src/b.service.ts",
        "import { ARepository } from './a.repository';\nexport class BService {\n  constructor(private repo: ARepository) {}\n  place() {\n    this.repo.save();\n  }\n}\n",
    ),
    (
        "src/c.controller.ts",
        "import { BService } from './b.service';\nexport class CController {\n  constructor(private service: BService) {}\n  post() {\n    this.service.place();\n  }\n}\n",
    ),
    ("src/d.loner.ts", "export class Loner {}\n"),
    ("src/b.service.spec.ts", "import { BService } from './b.service';\n"),
];

fn patch() -> String {
    FILES
        .iter()
        .map(|(p, text)| {
            let lines: String = text.lines().map(|l| format!("+{l}\n")).collect();
            let n = text.lines().count();
            format!(
                "diff --git a/{p} b/{p}\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/{p}\n@@ -0,0 +1,{n} @@\n{lines}"
            )
        })
        .collect()
}

fn change() -> App {
    app(patch_file("flow.patch", patch()), false)
}

fn changes(a: &App) -> Vec<&str> {
    let real = a.list_order().into_iter().filter(|&g| a.group_of(g).is_change());
    real.map(|g| a.keys[g].as_str()).collect()
}

const BY_FLOW: [&str; 4] = ["src/c.controller.ts", "src/b.service.ts", "src/a.repository.ts", "src/d.loner.ts"];

#[test]
fn the_switch_orders_the_list_and_the_reader_by_flow_and_back() {
    let mut rt = runtime(change());
    let by_risk: Vec<String> = changes(&rt.state).into_iter().map(str::to_owned).collect();
    assert_eq!(
        by_risk[1..],
        ["src/a.repository.ts", "src/b.service.ts", "src/d.loner.ts"],
        "must review, then by name"
    );
    tap(&mut rt, "smart-sort");
    let s = &rt.state;
    assert_eq!(s.status, "Smart sort: by code flow");
    assert_eq!(changes(s), BY_FLOW);
    assert_eq!(s.keys[..4], BY_FLOW, "the diff reads in the list's order");
    assert_eq!(s.walk_order(), s.list_order());
    let index = |key: &str| s.keys.iter().position(|k| k == key).unwrap();
    assert_eq!(
        s.listing().rows,
        [
            Row::Header(CHANGES),
            Row::Flow(Some(0), 3),
            Row::File(index(BY_FLOW[0])),
            Row::File(index(BY_FLOW[1])),
            Row::File(index(BY_FLOW[2])),
            Row::Flow(None, 1),
            Row::File(index(BY_FLOW[3])),
        ]
    );
    assert!(rt.find("list-flow-src/c.controller.ts").is_some() && rt.find("list-flow-").is_some());
    tap(&mut rt, "smart-sort");
    assert_eq!(rt.state.status, "Sorted by risk");
    assert_eq!(changes(&rt.state), by_risk);
    assert!(rt.find("list-flow-src/c.controller.ts").is_none());
}

#[test]
fn a_row_says_which_call_leads_to_it_and_sits_under_its_caller() {
    let mut a = change();
    a.toggle_smart_sort();
    let rt = runtime(a);
    let row = |key: &str| {
        let (_, y) = rt.find(&format!("file-{key}")).unwrap();
        let els = rt.elements();
        let row = els
            .into_iter()
            .find(|e| e.key.as_deref() == Some("row") && e.rect[1] <= y && y <= e.rect[1] + e.rect[3]);
        row.unwrap()
    };
    let help = |key: &str| row(key).help.unwrap_or_default();
    assert_eq!(help(BY_FLOW[0]), "src/c.controller.ts\nStep 1 · the flow starts here");
    assert_eq!(help(BY_FLOW[2]), "src/a.repository.ts\nStep 3 · called by b.service.ts · save");
    assert_eq!(help(BY_FLOW[3]), "src/d.loner.ts");
}

#[test]
fn the_reader_keeps_its_file_when_the_order_changes() {
    let mut rt = runtime(change());
    let g = rt.state.index_of("src/b.service.ts").unwrap();
    rt.update(|s, tx| s.goto_file(g, tx));
    settle(&mut rt);
    tap(&mut rt, "smart-sort");
    let cur = rt.state.current().unwrap();
    assert_eq!(rt.state.keys[cur], "src/b.service.ts");
}

#[test]
fn the_choice_is_saved_and_the_next_window_opens_with_it() {
    assert!(!Settings::default().smart_sort);
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    let open = || {
        let mut a = App::new(
            Launch {
                session: "t".into(),
                fixture: Some(patch_file("flow.patch", patch())),
                ..Launch::default()
            },
            Arc::new(Shared::default()),
            None,
            Some(path.clone()),
        );
        a.load_now();
        a
    };
    let mut first = open();
    assert!(!first.by_flow());
    first.toggle_smart_sort();
    assert!(first.by_flow() && Settings::load(&path).smart_sort);
    assert_eq!(changes(&open()), BY_FLOW);
}

#[test]
fn smart_sort_leaves_the_folder_tree_and_a_filter_narrows_its_flows() {
    let mut a = change();
    a.toggle_changes_mode();
    a.toggle_smart_sort();
    assert!(!a.board.folders, "the order shows at once");
    a.apply_filter(&rain_tree::TreeFilter {
        text: "repository".into(),
        ..Default::default()
    });
    let rows = a.listing().rows.clone();
    assert!(rows.contains(&Row::Flow(Some(0), 1)), "{rows:?}");
}
