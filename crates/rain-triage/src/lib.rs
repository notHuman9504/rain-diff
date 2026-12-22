//! Deterministic triage: every changed file gets a group and the reason for it, a risk where one
//! can be told without an agent, and a place in one stable order; plus the change's facts and
//! shape. The same input gives the same bytes.

pub mod flow;
pub mod rules;
mod ws;

use std::collections::{BTreeMap, BTreeSet};

use rain_core::overview::RiskLevel;
use rain_core::{FileDiff, FileStatus, FileTag, LineKind};
use rain_overview::Rated;
use serde::{Deserialize, Serialize};

pub use rain_core::{FlowStep, Group, Item, Reason, Shape};
pub use ws::{Ws, analyse};

/// Files over this many diff lines are their own group (and are not read for whitespace).
pub const HUGE_LINES: usize = 20_000;
/// A rename with at most this many changed lines reads as a move with edits.
pub const MOVE_EDITS: u32 = 5;
/// Changed lines past which a real change is worth a closer look.
pub const CHURN_LINES: u32 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupCount {
    pub group: Group,
    pub count: usize,
    /// Added plus removed lines.
    pub lines: u64,
    /// Every file's reason is trusted.
    pub trusted: bool,
    /// The first file's reason.
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestOff {
    pub key: String,
    pub line: u32,
    pub marker: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    pub files: usize,
    pub lines: u64,
    /// Files read one by one (Must, Review, Skim).
    pub real: usize,
    pub tests: usize,
    pub tests_added: usize,
    pub tests_removed: usize,
    /// Added lines in tests that skip, focus or ignore a test.
    pub tests_off: Vec<TestOff>,
    pub migrations: usize,
    pub renames: usize,
    pub binaries: usize,
    /// Real changes the overview's reading order never mentions (`None` without one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncited: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    #[default]
    Risk,
    /// Smart sort: as the code runs, across the three groups (see [`flow`]).
    Flow,
}

/// What `GET /api/triage` returns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Triage {
    pub shape: Shape,
    #[serde(default)]
    pub sort: Sort,
    pub groups: Vec<GroupCount>,
    /// In list order.
    pub items: Vec<Item>,
    pub facts: Facts,
}

impl Triage {
    pub fn tags(&self) -> BTreeMap<String, FileTag> {
        self.items.iter().map(|i| (i.key.clone(), i.group.tag())).collect()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Input<'a> {
    pub files: &'a [FileDiff],
    /// `<repoId>/<path>` per file.
    pub keys: &'a [String],
    /// Rename similarity per file (empty, or parallel to `files`).
    pub similarity: &'a [Option<u8>],
    /// Keys whose every change vanishes under `git diff -w`.
    pub formatting_only: Option<&'a BTreeSet<String>>,
    /// Keys whose every changed line is part of a block moved unchanged (see
    /// [`rain_core::moves`]).
    pub moved_only: Option<&'a BTreeSet<String>>,
    /// The overview's reading order by key; its presence also makes `Facts::uncited` known.
    pub rated: Option<&'a BTreeMap<String, Rated>>,
    /// Keys the overview's ignore globs cover.
    pub ignored: Option<&'a BTreeSet<String>>,
    /// Turns Smart sort on; the new text per file, where it was read.
    pub flow: Option<&'a [Option<String>]>,
    pub round: u32,
}

struct Decided {
    group: Group,
    reason: Reason,
    risk: Option<RiskLevel>,
    notes: Vec<String>,
    real_line: Option<u32>,
    moved_from: Option<(String, u32)>,
}

/// A file whose changes are whitespace and re-wrapped code: a reading of the lines, not a fact
/// git gives, so the reason is not trusted.
const REWRAPPED: &str = "formatting-only (re-wrapped)";

/// A file whose changes are all blocks found again elsewhere: matched text, so not trusted.
const MOVED_BLOCKS: &str = "moved blocks (same lines elsewhere)";

fn reason(group: Group, trusted: bool, text: impl Into<String>) -> Reason {
    Reason {
        group,
        trusted,
        text: text.into(),
    }
}

/// `key` with its path replaced by `path` (same repo prefix).
fn sibling_key(key: &str, f: &FileDiff, path: &str) -> String {
    format!("{}{path}", &key[..key.len().saturating_sub(f.path.len())])
}

fn generated_reason(f: &FileDiff) -> Option<&'static str> {
    if rain_git::generated::generated_path(&f.path) {
        return Some("generated (path rule)");
    }
    let header = rain_git::header_from_diff(f).is_some_and(|h| rain_git::generated::generated_header(&f.path, &h));
    match (header, f.generated) {
        (true, _) => Some("generated (header)"),
        (false, true) => Some("generated (linguist-generated or header)"),
        (false, false) => None,
    }
}

fn decide(f: &FileDiff, key: &str, similarity: Option<u8>, input: &Input, is_test: bool) -> Decided {
    let changes = f.additions + f.deletions;
    let grouped = |group, text: &str| Decided {
        group,
        reason: reason(group, true, text),
        risk: None,
        notes: Vec::new(),
        real_line: None,
        moved_from: None,
    };
    if f.binary {
        return grouped(Group::Binary, "binary");
    }
    if rules::lockfile(&f.path) {
        return grouped(Group::Lockfile, "lockfile");
    }
    let migration = rules::migration(&f.path);
    let mut found: Vec<(RiskLevel, String)> = Vec::new();
    if migration {
        found.push((RiskLevel::High, "migration".into()));
    }
    let added = f
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == LineKind::Added)
        .map(|(i, _)| f.line_text(i as u32));
    if let Some(what) = rules::public_api(&f.path, added) {
        found.push((RiskLevel::High, format!("public API ({what})")));
    }
    if let Some(word) = rules::money_word(&f.path) {
        found.push((RiskLevel::High, format!("money path ({word})")));
    }
    // A risky file is not hidden on a header, a whitespace check or the overview's ignore list.
    let risky = !found.is_empty();
    let mut overridden: Option<String> = None;
    match generated_reason(f) {
        Some(why) if risky && why != "generated (path rule)" => overridden = Some(why.into()),
        Some(why) => return grouped(Group::Generated, why),
        None => {}
    }
    if f.lines.len() > HUGE_LINES {
        return grouped(Group::Huge, &format!("huge ({} diff lines)", f.lines.len()));
    }
    let renamed = f.status == FileStatus::Renamed && f.old_path.is_some();
    if renamed && (similarity == Some(100) || changes == 0) {
        return grouped(
            Group::Moves,
            if similarity == Some(100) {
                "moved (R100)"
            } else {
                "moved (no changes)"
            },
        );
    }
    let w = analyse(f);
    let formatting = if input.formatting_only.is_some_and(|s| s.contains(key)) && !ws::indent_sensitive(&f.path) {
        Some("formatting-only (-w empty)")
    } else if w.changed > 0 && w.real == 0 && w.rewrapped > 0 {
        Some(REWRAPPED)
    } else if w.changed > 0 && w.real == 0 {
        Some("formatting-only (whitespace)")
    } else {
        None
    };
    for (skip, group) in [
        (formatting, Group::FormattingOnly),
        (
            input.moved_only.is_some_and(|s| s.contains(key)).then_some(MOVED_BLOCKS),
            Group::Moves,
        ),
        (
            input.ignored.is_some_and(|s| s.contains(key)).then_some("ignored (overview)"),
            Group::Ignored,
        ),
    ] {
        match skip {
            Some(why) if risky => overridden = overridden.or(Some(why.into())),
            Some(why) => {
                let mut d = grouped(group, why);
                d.reason.trusted = why != REWRAPPED && why != MOVED_BLOCKS;
                return d;
            }
            None => {}
        }
    }
    if is_test && !migration {
        return grouped(Group::Tests, "test");
    }

    if changes > CHURN_LINES {
        found.push((RiskLevel::Medium, format!("heuristic: churn ({changes} lines)")));
    }
    let real_line = (w.real == 1 && w.matched + w.rewrapped > 0).then_some(w.real_line).flatten();
    let moved_from = renamed.then(|| (sibling_key(key, f, f.old_path.as_deref().unwrap_or_default()), changes));
    let mut notes: Vec<String> = found.iter().skip(1).map(|(_, t)| t.clone()).collect();
    notes.extend(overridden);
    if let Some(l) = real_line {
        notes.push(format!("formatting + real line (L{l})"));
    }
    if let Some((old, n)) = &moved_from {
        notes.push(format!("moved from {old}, {n} edits"));
    }
    let risk = found.iter().map(|(r, _)| *r).max();
    let group = if risk == Some(RiskLevel::High) {
        Group::Must
    } else {
        Group::Review
    };
    let reason = match found.first() {
        Some((_, text)) => reason(group, false, text.clone()),
        None => match (real_line, &moved_from) {
            (Some(l), _) => reason(group, true, format!("formatting + real line (L{l})")),
            (None, Some((_, n))) if *n <= MOVE_EDITS => reason(group, true, format!("moved with {n} edits (rename)")),
            _ => reason(group, true, "change"),
        },
    };
    Decided {
        group,
        reason,
        risk,
        notes,
        real_line,
        moved_from,
    }
}

/// Classifies every file of `input` and orders them: Must, Review, Skim (the overview's narrative
/// order first, then by key), then tests beside their subjects, then moves, formatting-only,
/// generated, lockfiles, huge, binary and ignored files (by key). With [`Input::flow`] the first
/// three are one run in the order the code runs.
pub fn classify(input: &Input) -> Triage {
    let files = input.files;
    let keys = input.keys;
    let n = files.len().min(keys.len());
    let test_stems: Vec<Option<String>> = files.iter().take(n).map(|f| rules::test_stem(&f.path)).collect();

    let mut subjects: BTreeMap<(u16, &str), &str> = BTreeMap::new();
    let mut by_key: Vec<usize> = (0..n).collect();
    by_key.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
    for &i in &by_key {
        if test_stems[i].is_none() && !files[i].binary {
            subjects
                .entry((files[i].repo, rules::subject_stem(&files[i].path)))
                .or_insert(keys[i].as_str());
        }
    }

    let tested: Vec<Option<&str>> = (0..n)
        .map(|i| {
            test_stems[i]
                .as_deref()
                .and_then(|s| subjects.get(&(files[i].repo, s)).copied())
                .filter(|p| *p != keys[i])
        })
        .collect();
    let mut subject_tests: BTreeMap<&str, &str> = BTreeMap::new();
    for &i in &by_key {
        if let Some(p) = tested[i] {
            subject_tests.entry(p).or_insert(keys[i].as_str());
        }
    }

    let mut items: Vec<Item> = Vec::with_capacity(n);
    for i in 0..n {
        let (f, key) = (&files[i], keys[i].as_str());
        let pair = tested[i].or_else(|| subject_tests.get(key).copied());
        let mut d = decide(f, key, input.similarity.get(i).copied().flatten(), input, test_stems[i].is_some());
        if d.group == Group::Tests
            && let Some(p) = tested[i]
        {
            d.reason.text = format!("test (pairs {})", rules::file_name(p));
        }
        let rated = input.rated.and_then(|r| r.get(key));
        let mut why = None;
        if let Some(r) = rated {
            // The agent can raise a rule's risk, not lower it.
            let floor = d.risk.filter(|_| d.group.is_change());
            let risk = floor.max(r.risk);
            let agent = Group::from_risk(risk);
            if d.group.is_change() || agent == Group::Must {
                d.group = agent;
                if floor.is_none() || r.risk > floor {
                    d.risk = risk;
                    let text = match r.risk {
                        Some(risk) => format!("rated {} (overview)", format!("{risk:?}").to_ascii_lowercase()),
                        None => "cited (overview)".to_owned(),
                    };
                    d.reason = reason(agent, false, text);
                }
            }
            why = Some(r.why.clone()).filter(|w| !w.is_empty());
        }
        if d.group == Group::Must && pair.is_none() && test_stems[i].is_none() {
            d.notes.push("no test touched".into());
        }
        if why.is_none() && !d.notes.is_empty() {
            why = Some(d.notes.join("; "));
        }
        d.reason.group = d.group;
        items.push(Item {
            key: key.to_owned(),
            group: d.group,
            reason: d.reason,
            risk: d.risk,
            why,
            real_line: d.real_line,
            pair: pair.map(str::to_owned),
            moved_from: d.moved_from,
            flow: None,
        });
    }
    let index: BTreeMap<&str, usize> = (0..n).map(|i| (keys[i].as_str(), i)).collect();
    let line_count = |key: &str| index.get(key).map_or(0, |&i| u64::from(files[i].additions + files[i].deletions));
    let mut run_order: BTreeMap<usize, usize> = BTreeMap::new();
    if let Some(texts) = input.flow {
        let changes: Vec<usize> = by_key.iter().copied().filter(|&i| items[i].group.is_change()).collect();
        for (at, placed) in flow::order(files, texts, &changes).into_iter().enumerate() {
            run_order.insert(placed.file, at);
            items[placed.file].flow = placed.step.map(|s| FlowStep {
                entry: keys[s.entry].clone(),
                step: s.step,
                depth: s.depth,
                from: s.from.map(|f| keys[f].clone()),
                via: s.via,
            });
        }
    }
    let rank = |group: Group| {
        if input.flow.is_some() && group.is_change() {
            Group::Must
        } else {
            group
        }
    };
    let cited = |key: &str| input.rated.and_then(|r| r.get(key)).map_or(usize::MAX, |r| r.order);
    let mut order = by_key;
    order.sort_by_key(|&i| {
        let item = &items[i];
        let position = match run_order.get(&i) {
            Some(&at) => at,
            None if item.group.is_change() => cited(&item.key),
            None => 0,
        };
        (rank(item.group), position)
    });
    let place: BTreeMap<&str, usize> = order.iter().enumerate().map(|(p, &i)| (keys[i].as_str(), p)).collect();
    order.sort_by_key(|&i| {
        let item = &items[i];
        let key = if item.group == Group::Tests {
            item.pair.as_deref()
        } else {
            Some(item.key.as_str())
        };
        let position = key.and_then(|k| place.get(k)).copied().unwrap_or(usize::MAX);
        (rank(item.group), position)
    });
    let mut slots: Vec<Option<Item>> = items.into_iter().map(Some).collect();
    let items: Vec<Item> = order.into_iter().filter_map(|i| slots[i].take()).collect();

    let mut by_group: BTreeMap<Group, Vec<&Item>> = BTreeMap::new();
    for i in &items {
        by_group.entry(i.group).or_default().push(i);
    }
    let groups: Vec<GroupCount> = by_group
        .into_values()
        .map(|group| GroupCount {
            group: group[0].group,
            count: group.len(),
            lines: group.iter().map(|i| line_count(&i.key)).sum(),
            trusted: group.iter().all(|i| i.reason.trusted),
            reason: group[0].reason.text.clone(),
        })
        .collect();

    let mut facts = Facts {
        files: n,
        lines: (0..n).map(|i| u64::from(files[i].additions + files[i].deletions)).sum(),
        real: items.iter().filter(|i| i.group.is_change()).count(),
        uncited: input
            .rated
            .map(|r| items.iter().filter(|i| i.group.is_change() && !r.contains_key(&i.key)).count()),
        ..Facts::default()
    };
    for i in 0..n {
        let f = &files[i];
        let is_test = test_stems[i].is_some();
        if is_test {
            facts.tests += 1;
            facts.tests_added += usize::from(f.status == FileStatus::Added);
            facts.tests_removed += usize::from(f.status == FileStatus::Deleted);
        }
        facts.migrations += usize::from(rules::migration(&f.path));
        facts.renames += usize::from(f.status == FileStatus::Renamed);
        facts.binaries += usize::from(f.binary);
        if (is_test || f.path.ends_with(".rs")) && f.lines.len() <= HUGE_LINES {
            for (j, l) in f.lines.iter().enumerate() {
                if l.kind == LineKind::Added
                    && let Some(m) = rules::test_off_in(&f.path, f.line_text(j as u32))
                {
                    facts.tests_off.push(TestOff {
                        key: keys[i].clone(),
                        line: l.new,
                        marker: m.to_owned(),
                    });
                }
            }
        }
    }
    facts.tests_off.sort_by(|a, b| (&a.key, a.line).cmp(&(&b.key, b.line)));

    let grouped_lines: u64 = groups
        .iter()
        .filter(|g| matches!(g.group, Group::Generated | Group::Lockfile | Group::Huge))
        .map(|g| g.lines)
        .sum();
    let shape = if facts.files < 10 && facts.lines < 200 {
        Shape::Tiny
    } else if input.round >= 2 {
        Shape::Iterative
    } else if grouped_lines * 2 > facts.lines {
        Shape::GeneratedHuge
    } else if facts.files >= 100 && facts.files - facts.real > facts.real {
        Shape::SparseHuge
    } else {
        Shape::Dense
    };

    Triage {
        shape,
        sort: if input.flow.is_some() { Sort::Flow } else { Sort::Risk },
        groups,
        items,
        facts,
    }
}
