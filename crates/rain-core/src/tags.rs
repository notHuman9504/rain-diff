//! File tags and the triage groups used by the review list and saved sessions.

use serde::{Deserialize, Serialize};

use crate::overview::RiskLevel;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileTag {
    MustReview,
    Review,
    Skim,
    FormattingOnly,
    Generated,
    Ignored,
    Uncovered,
}

impl FileTag {
    pub const ALL: [FileTag; 7] = [
        FileTag::MustReview,
        FileTag::Review,
        FileTag::Skim,
        FileTag::FormattingOnly,
        FileTag::Generated,
        FileTag::Ignored,
        FileTag::Uncovered,
    ];

    /// critical/high → must review, medium → review, low → skim, unrated → review.
    pub fn from_risk(r: Option<RiskLevel>) -> FileTag {
        match r {
            Some(RiskLevel::Critical | RiskLevel::High) => FileTag::MustReview,
            Some(RiskLevel::Medium) | None => FileTag::Review,
            Some(RiskLevel::Low) => FileTag::Skim,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            FileTag::MustReview => "Must review",
            FileTag::Review => "Review",
            FileTag::Skim => "Skim",
            FileTag::FormattingOnly => "Formatting only",
            FileTag::Generated => "Generated",
            FileTag::Ignored => "Ignored",
            FileTag::Uncovered => "Uncovered",
        }
    }

    /// A short mark that reads without colour.
    pub fn glyph(&self) -> &'static str {
        match self {
            FileTag::MustReview => "!!",
            FileTag::Review => "!",
            FileTag::Skim => "~",
            FileTag::FormattingOnly => "ws",
            FileTag::Generated => "gen",
            FileTag::Ignored => "-",
            FileTag::Uncovered => "?",
        }
    }

    /// Map the tag to its triage group. Uncovered files go to [review](Group::Review).
    pub fn group(&self) -> Group {
        match self {
            FileTag::MustReview => Group::Must,
            FileTag::Review | FileTag::Uncovered => Group::Review,
            FileTag::Skim => Group::Skim,
            FileTag::FormattingOnly => Group::FormattingOnly,
            FileTag::Generated => Group::Generated,
            FileTag::Ignored => Group::Ignored,
        }
    }
}

/// Triage groups in list order. Reviewers read the first three file by file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Group {
    Must,
    #[default]
    Review,
    Skim,
    Tests,
    Moves,
    FormattingOnly,
    Generated,
    Lockfile,
    Huge,
    Binary,
    Ignored,
}

impl Group {
    pub const ALL: [Group; 11] = [
        Group::Must,
        Group::Review,
        Group::Skim,
        Group::Tests,
        Group::Moves,
        Group::FormattingOnly,
        Group::Generated,
        Group::Lockfile,
        Group::Huge,
        Group::Binary,
        Group::Ignored,
    ];

    /// Triage name for [Self::is_real].
    pub fn is_change(self) -> bool {
        self.is_real()
    }

    /// Whether the reviewer reads each file in this group individually.
    pub fn is_real(&self) -> bool {
        matches!(self, Group::Must | Group::Review | Group::Skim)
    }

    /// Return the file tree filter tag. Several groups can share a tag.
    pub fn tag(self) -> FileTag {
        match self {
            Group::Must => FileTag::MustReview,
            Group::Review | Group::Tests | Group::Huge => FileTag::Review,
            Group::Skim | Group::Moves | Group::Binary => FileTag::Skim,
            Group::FormattingOnly => FileTag::FormattingOnly,
            Group::Generated | Group::Lockfile => FileTag::Generated,
            Group::Ignored => FileTag::Ignored,
        }
    }

    pub fn from_risk(r: Option<RiskLevel>) -> Group {
        FileTag::from_risk(r).group()
    }

    pub fn label(&self) -> &'static str {
        match self {
            Group::Must => "Must",
            Group::Review => "Review",
            Group::Skim => "Skim",
            Group::Tests => "Tests",
            Group::Moves => "Moves",
            Group::FormattingOnly => "Formatting-only",
            Group::Generated => "Generated",
            Group::Lockfile => "Lockfile",
            Group::Huge => "Huge",
            Group::Binary => "Binary",
            Group::Ignored => "Ignored",
        }
    }

    pub fn glyph(&self) -> &'static str {
        match self {
            Group::Must => "!!",
            Group::Review => "!",
            Group::Skim => "~",
            Group::Tests => "t",
            Group::Moves => "mv",
            Group::FormattingOnly => "ws",
            Group::Generated => "gen",
            Group::Lockfile => "lock",
            Group::Huge => "big",
            Group::Binary => "bin",
            Group::Ignored => "-",
        }
    }
}

/// A trusted reason comes from a diff or path rule. Other reasons are heuristics or agent ratings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub group: Group,
    pub trusted: bool,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// `<repo>/<path>` in multi-repo sessions, else the path.
    pub key: String,
    pub group: Group,
    pub reason: Reason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<RiskLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// A formatting change with one real line, which keeps the file out of FormattingOnly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_line: Option<u32>,
    /// Test ↔ subject key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<String>,
    /// Old key and the number of edited lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<(String, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<FlowStep>,
}

/// Where Smart sort put a file: `entry` and `from` are keys, `via` the name `from` calls.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowStep {
    pub entry: String,
    pub step: u32,
    pub depth: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

/// The shape of a change, which picks the reader mode and list state on first open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    Tiny,
    #[default]
    Dense,
    SparseHuge,
    GeneratedHuge,
    Iterative,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_map_to_groups_and_groups_serialize_kebab() {
        assert_eq!(FileTag::MustReview.group(), Group::Must);
        assert_eq!(FileTag::Uncovered.group(), Group::Review);
        assert_eq!(FileTag::FormattingOnly.group(), Group::FormattingOnly);
        assert_eq!(Group::from_risk(Some(RiskLevel::Low)), Group::Skim);
        assert_eq!(serde_json::to_string(&Group::FormattingOnly).unwrap(), r#""formatting-only""#);
        assert!(Group::ALL.iter().all(|g| !g.label().is_empty() && !g.glyph().is_empty()));
        assert_eq!(Group::ALL.iter().filter(|g| g.is_real()).count(), 3);
        let i = Item {
            key: "server/a.cs".into(),
            moved_from: Some(("server/b.cs".into(), 2)),
            ..Item::default()
        };
        let s = serde_json::to_string(&i).unwrap();
        assert_eq!(
            s,
            r#"{"key":"server/a.cs","group":"review","reason":{"group":"review","trusted":false,"text":""},"movedFrom":["server/b.cs",2]}"#
        );
        assert_eq!(serde_json::from_str::<Item>(&s).unwrap(), i);
    }

    #[test]
    fn risk_maps_to_tags() {
        assert_eq!(FileTag::from_risk(Some(RiskLevel::Critical)), FileTag::MustReview);
        assert_eq!(FileTag::from_risk(Some(RiskLevel::High)), FileTag::MustReview);
        assert_eq!(FileTag::from_risk(Some(RiskLevel::Medium)), FileTag::Review);
        assert_eq!(FileTag::from_risk(Some(RiskLevel::Low)), FileTag::Skim);
        assert_eq!(FileTag::from_risk(None), FileTag::Review);
        assert!(FileTag::ALL.iter().all(|t| !t.label().is_empty() && !t.glyph().is_empty()));
    }
}
