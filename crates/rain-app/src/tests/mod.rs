//! Shared helpers; each area's tests live in its own file.

mod ask;
mod board;
mod brief;
mod chords;
mod composer;
mod conversation;
mod counts;
#[cfg(feature = "design-mode")]
mod design;
#[cfg(feature = "design-mode")]
mod design_input;
mod edits;
mod extras;
mod filter;
mod find;
mod folds;
mod layout;
mod listing;
mod map_diagrams;
mod moves;
mod notes;
mod overview;
mod peek;
mod picker;
mod playground;
mod profiles;
mod remote;
mod rest;
mod rounds;
mod ruler;
mod selection;
mod shell;
mod smart_sort;
mod space;
mod theme;
mod tour;
mod verify;
mod vim;
mod wholefile;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use rain_core::{Launch, RepoLaunch, Shared};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use super::*;

/// Counts the allocations each thread makes, so a test can check a frame's budget.
struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

fn count() {
    let _ = ALLOCS.try_with(|n| n.set(n.get() + 1));
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// How many allocations this thread has made.
pub(crate) fn allocations() -> u64 {
    ALLOCS.with(Cell::get)
}

fn ms(start: std::time::Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

/// The median and 95th percentile of a timing sample.
fn quantiles(times: &mut [f64]) -> (f64, f64) {
    times.sort_by(f64::total_cmp);
    let last = times.len().saturating_sub(1) as f64;
    let at = |p: f64| times.get((last * p).round() as usize).copied().unwrap_or(0.0);
    (at(0.5), at(0.95))
}

fn style(id: &str) -> usize {
    rain_lab::registry().iter().position(|s| s.id() == id).unwrap()
}

pub(crate) fn workspace(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

pub(crate) fn story() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/story.patch")
}

fn story_brief() -> rain_core::brief::BriefDoc {
    let mut doc: rain_core::brief::BriefDoc = serde_json::from_str(include_str!("../../../../fixtures/brief/story.json")).unwrap();
    doc.assign_ids();
    doc
}

pub(crate) fn overview() -> PathBuf {
    workspace("fixtures/overview/sample-overview-schema.json")
}

// Keep fixtures alive through teardown of the app and its workers, even when a test panics.
struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn temp_dir() -> PathBuf {
    use rain_comments::clock::new_id;
    thread_local! {
        static ROOT: ScratchDir = {
            let root = std::env::temp_dir().join(format!("rain-app-test-{}", new_id()));
            std::fs::create_dir(&root).unwrap();
            ScratchDir(root)
        };
    }
    ROOT.with(|root| root.0.join(new_id()))
}

/// Write a test patch that lives until the test thread exits.
pub(crate) fn patch_file(name: &str, text: impl AsRef<[u8]>) -> PathBuf {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

/// Look up a scene by name.
pub(crate) fn shell_scene(name: &str) -> fn(&mut App) {
    crate::spec().scenes.iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap()
}

pub(crate) fn app_with(launch: Launch) -> App {
    let dir = temp_dir();
    let mut a = App::new(
        launch,
        Arc::new(Shared::default()),
        Some(dir.join("sessions")),
        Some(dir.join("settings.json")),
    );
    a.load_now();
    a
}

pub(crate) fn app(fixture: PathBuf, with_overview: bool) -> App {
    app_with(Launch {
        session: "t".into(),
        fixture: Some(fixture),
        overview: with_overview.then(overview),
        ..Launch::default()
    })
}

pub(crate) fn runtime(a: App) -> Runtime<App> {
    sized_runtime(a, (1600.0, 1000.0))
}

pub(crate) fn sized_runtime(a: App, size: (f32, f32)) -> Runtime<App> {
    let mut rt = Runtime::new(
        a,
        view,
        size,
        Env {
            system_dark: true,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.poll = Some(|s: &mut App, _, tx| s.poll(tx));
    rt.set_font_smoothing(rune::FontSmoothing::Off);
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

pub(crate) fn settle(rt: &mut Runtime<App>) {
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
}

pub(crate) fn press(rt: &mut Runtime<App>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

/// Tabs until the element keyed `key` has focus; false when it never does.
pub(crate) fn tab_to(rt: &mut Runtime<App>, key: &str) -> bool {
    for _ in 0..400 {
        press(rt, Key::Tab, Mods::default());
        if rt
            .elements()
            .iter()
            .any(|e| e.focused && !e.exiting && e.key.as_deref() == Some(key))
        {
            return true;
        }
    }
    false
}

pub(crate) fn typed(rt: &mut Runtime<App>, s: &str) {
    for c in s.chars() {
        press(rt, Key::Text(c.to_string()), Mods::default());
    }
}

pub(crate) fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

pub(crate) fn ctrl_shift() -> Mods {
    Mods { shift: true, ..ctrl() }
}

pub(crate) fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

/// Hovers `key` (header actions show on hover), then presses it.
pub(crate) fn tap(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.pointer_move(x, y);
    settle(rt);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

pub(crate) fn live(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

pub(crate) fn help(rt: &Runtime<App>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.help)
}

pub(crate) fn story_rt() -> Runtime<App> {
    let mut rt = runtime(app(story(), true));
    typed(&mut rt, "jj");
    rt
}

pub(crate) fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

pub(crate) fn git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

pub(crate) fn numbered(n: usize, edit: impl Fn(usize) -> String) -> String {
    (1..=n).map(|i| edit(i) + "\n").collect()
}

fn empty_repo() -> PathBuf {
    let d = temp_dir().join("repo");
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@t.invalid"),
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
    ] {
        git(&d, &["config", k, v]);
    }
    d
}

/// A repo whose last commit changes line 40 of a.cs and only re-indents ws.cs.
pub(crate) fn scratch_repo() -> PathBuf {
    let d = empty_repo();
    std::fs::write(d.join("a.cs"), numbered(80, |i| format!("int a{i};"))).unwrap();
    std::fs::write(d.join("ws.cs"), "class W {\n    int x;\n}\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-q", "-m", "one"]);
    std::fs::write(
        d.join("a.cs"),
        numbered(80, |i| if i == 40 { "int forty;".into() } else { format!("int a{i};") }),
    )
    .unwrap();
    std::fs::write(d.join("ws.cs"), "class W {\n\tint x;\n}\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-q", "-m", "two"]);
    d
}

pub(crate) fn repo_app(dir: &std::path::Path, shared: Arc<Shared>, ignore_whitespace: bool) -> App {
    repo_app_from(dir, "HEAD~1", shared, ignore_whitespace)
}

pub(crate) fn repo_app_from(dir: &std::path::Path, base: &str, shared: Arc<Shared>, ignore_whitespace: bool) -> App {
    let mut a = App::new(
        Launch {
            session: "t".into(),
            repos: vec![RepoLaunch {
                dir: dir.to_path_buf(),
                base: base.into(),
                target: "HEAD".into(),
                ..RepoLaunch::default()
            }],
            ignore_whitespace,
            ..Launch::default()
        },
        shared,
        None,
        None,
    );
    a.load_now();
    a
}
