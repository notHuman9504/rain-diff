//! Smart sort: the changed files in the order the code runs. The entry point (a route, a
//! controller, a screen) comes first, then each file it calls in the order it calls them, then the
//! types they share. It reads names, not types: a call counts only when one changed file owns the
//! name, so a link can be missed but is seldom wrong. The same input gives the same order.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use rain_core::{FileDiff, FileStatus, LineKind};

use crate::rules::{file_name, migration, subject_stem, words};

const MAX_FILES: usize = 2_000;
pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub file: usize,
    pub step: Option<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub entry: usize,
    pub step: u32,
    pub depth: u32,
    pub from: Option<usize>,
    pub via: Option<String>,
}

/// Orders `include` (indices into `files`, whose own order breaks ties). `texts` holds the new text
/// of a file where it was read; a file without one is judged by what its diff shows.
pub fn order(files: &[FileDiff], texts: &[Option<String>], include: &[usize]) -> Vec<Placed> {
    let read_calls = include.len() <= MAX_FILES;
    let shown: Vec<(Cow<str>, bool)> = include
        .iter()
        .map(|&i| match texts.get(i).and_then(Option::as_deref) {
            _ if !read_calls => (Cow::Borrowed(""), false),
            Some(t) => (Cow::Borrowed(clip(t)), true),
            None => (Cow::Owned(diff_text(&files[i])), false),
        })
        .collect();
    let nodes: Vec<Node> = include
        .iter()
        .zip(&shown)
        .map(|(&i, (text, whole))| Node::read(&files[i], text, *whole))
        .collect();
    let calls = link(&nodes);
    let mut placed = walk(&nodes, &calls);
    for p in &mut placed {
        p.file = include[p.file];
        if let Some(s) = &mut p.step {
            s.entry = include[s.entry];
            s.from = s.from.map(|f| include[f]);
        }
    }
    placed
}

pub fn reads(path: &str) -> bool {
    Family::of(path).is_some()
}

fn clip(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_BYTES)]
}

fn diff_text(f: &FileDiff) -> String {
    let hidden = if f.status == FileStatus::Deleted {
        LineKind::Added
    } else {
        LineKind::Removed
    };
    let mut out = String::new();
    for (i, l) in f.lines.iter().enumerate().filter(|(_, l)| l.kind != hidden) {
        let line = f.line_text(i as u32);
        // A hunk can start inside a block comment; its lines are words, not calls.
        if l.kind != hidden && !line.trim_start().starts_with('*') {
            out.push_str(line);
        }
        out.push('\n');
        if out.len() >= MAX_BYTES {
            break;
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Family {
    Js,
    Jvm,
    Swift,
    CSharp,
    Go,
    Python,
    Rust,
    Php,
    Ruby,
    Dart,
    C,
}

impl Family {
    fn of(path: &str) -> Option<Family> {
        let name = file_name(path);
        Some(match name.rsplit_once('.')?.1 {
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" | "vue" | "svelte" => Family::Js,
            "kt" | "kts" | "java" | "scala" => Family::Jvm,
            "swift" => Family::Swift,
            "cs" => Family::CSharp,
            "go" => Family::Go,
            "py" => Family::Python,
            "rs" => Family::Rust,
            "php" => Family::Php,
            "rb" => Family::Ruby,
            "dart" => Family::Dart,
            "c" | "h" | "cc" | "cpp" | "hpp" | "m" | "mm" => Family::C,
            _ => return None,
        })
    }

    fn hash_comments(self) -> bool {
        matches!(self, Family::Python | Family::Ruby | Family::Php)
    }

    fn triple_quotes(self) -> bool {
        matches!(self, Family::Jvm | Family::Swift | Family::Python | Family::CSharp | Family::Dart)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Class,
    /// An interface, protocol, trait or abstract class: other files implement it.
    Contract,
    Data,
    Func,
    Extension,
    Value,
}

struct Def<'a> {
    name: &'a str,
    kind: Kind,
    /// It has steps to read, not only a shape or a value.
    runs: bool,
}

struct Import<'a> {
    spec: &'a str,
    names: Vec<(&'a str, &'a str)>,
    at: usize,
}

struct Node<'a> {
    repo: u16,
    path: &'a str,
    family: Option<Family>,
    /// The whole file was read, so its imports are known.
    whole: bool,
    layer: u8,
    /// A file that sets others up (a module, a route) rather than calling them in turn.
    wiring: bool,
    data: bool,
    /// A script that only passes on other files' names; its callers link past it.
    barrel: bool,
    tokens: Vec<Token<'a>>,
    defs: Vec<Def<'a>>,
    bases: Vec<(&'a str, &'a str)>,
    imports: Vec<Import<'a>>,
}

impl<'a> Node<'a> {
    fn read(f: &'a FileDiff, text: &'a str, whole: bool) -> Node<'a> {
        let family = Family::of(&f.path);
        let mut tokens = family.map_or_else(Vec::new, |fam| lex(text, fam));
        let imports = if family == Some(Family::Js) {
            take_imports(&mut tokens)
        } else {
            Vec::new()
        };
        let (defs, bases) = family.map_or_else(Default::default, |fam| definitions(&tokens, fam));
        let (layer, wiring) = layer(&f.path);
        let shapes = !defs.is_empty() && defs.iter().all(|d| !d.runs);
        Node {
            repo: f.repo,
            path: &f.path,
            family,
            whole,
            layer,
            wiring,
            data: layer == TYPES || shapes && layer == UNKNOWN,
            barrel: !imports.is_empty() && tokens.iter().all(|t| t.what == What::Import || t.is(";")),
            tokens,
            defs,
            bases,
            imports,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Word,
    Text,
    Mark,
    Import,
}

#[derive(Clone, Copy, Debug)]
struct Token<'a> {
    what: What,
    text: &'a str,
    top: bool,
    first: bool,
}

impl Token<'_> {
    fn is(&self, mark: &str) -> bool {
        self.what == What::Mark && self.text == mark
    }

    fn word(&self, word: &str) -> bool {
        self.what == What::Word && self.text == word
    }
}

fn lex(text: &str, family: Family) -> Vec<Token<'_>> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 5);
    let mut top = !matches!(b.first(), Some(b' ' | b'\t'));
    // Where the line starts in `out`.
    let mut line = 0;
    let mut holes: Vec<u32> = Vec::new();
    let mut in_template = false;
    let mut i = 0;
    while i < b.len() {
        if in_template {
            match b[i] {
                b'\\' => i += 1,
                b'`' => in_template = false,
                b'$' if b.get(i + 1) == Some(&b'{') => {
                    holes.push(0);
                    in_template = false;
                    i += 1;
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        let c = b[i];
        let rest = &b[i..];
        let start = i;
        match c {
            b'\n' => {
                top = !matches!(b.get(i + 1), Some(b' ' | b'\t'));
                line = out.len();
                i += 1;
            }
            _ if c.is_ascii_whitespace() => i += 1,
            b'#' if family.hash_comments() && !rest.starts_with(b"#[") => i += until(rest, b"\n"),
            b'/' if rest.starts_with(b"//") && !matches!(family, Family::Python | Family::Ruby) => i += until(rest, b"\n"),
            b'/' if rest.starts_with(b"/*") => i += 2 + past(&rest[2..], b"*/"),
            b'"' | b'\'' if family.triple_quotes() && rest.starts_with(&[c, c, c]) => i += 3 + past(&rest[3..], &[c, c, c]),
            b'r' if family == Family::Rust && raw_string(rest).is_some() => i += raw_string(rest).unwrap_or(1),
            // A lifetime, not a character.
            b'\'' if family == Family::Rust && rest.get(1).is_some_and(|&n| word_byte(n)) && rest.get(2) != Some(&b'\'') => i += 1,
            b'`' if family == Family::Js => {
                in_template = true;
                i += 1;
            }
            b'"' | b'\'' | b'`' => {
                let spans_lines = c == b'`' || matches!(family, Family::Rust | Family::Php | Family::Ruby);
                i += 1;
                while i < b.len() && b[i] != c && (spans_lines || b[i] != b'\n') {
                    i += if b[i] == b'\\' && c != b'`' { 2 } else { 1 };
                }
                i = i.min(b.len());
                if let Some(text) = text.get(start + 1..i) {
                    out.push(Token {
                        what: What::Text,
                        text,
                        top,
                        first: line == out.len(),
                    });
                }
                i += usize::from(b.get(i) == Some(&c));
            }
            _ if word_byte(c) => {
                while i < b.len() && word_byte(b[i]) {
                    i += 1;
                }
                if !c.is_ascii_digit() {
                    out.push(Token {
                        what: What::Word,
                        text: &text[start..i],
                        top,
                        first: line == out.len(),
                    });
                }
            }
            _ => {
                match (c, holes.last_mut()) {
                    (b'{', Some(n)) => *n += 1,
                    (b'}', Some(0)) => {
                        holes.pop();
                        in_template = true;
                    }
                    (b'}', Some(n)) => *n -= 1,
                    _ => {}
                }
                i += 1;
                if !in_template {
                    out.push(Token {
                        what: What::Mark,
                        text: &text[start..i],
                        top,
                        first: line == out.len(),
                    });
                }
            }
        }
    }
    out
}

fn word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

fn until(b: &[u8], end: &[u8]) -> usize {
    b.windows(end.len()).position(|w| w == end).unwrap_or(b.len())
}

fn past(b: &[u8], end: &[u8]) -> usize {
    b.windows(end.len()).position(|w| w == end).map_or(b.len(), |at| at + end.len())
}

fn raw_string(b: &[u8]) -> Option<usize> {
    let hashes = b[1..].iter().take_while(|&&c| c == b'#').count();
    (b.get(1 + hashes) == Some(&b'"')).then(|| {
        let mut end = vec![b'"'];
        end.resize(1 + hashes, b'#');
        2 + hashes + past(&b[2 + hashes..], &end)
    })
}

/// Takes the import statements out of `t` (their tokens stay, marked) so a name counts as used
/// only where the code uses it.
fn take_imports<'a>(t: &mut [Token<'a>]) -> Vec<Import<'a>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let next = t.get(i + 1).copied();
        let called = next.is_some_and(|n| n.is("("));
        if (t[i].word("import") || t[i].word("require")) && called {
            if let Some(spec) = t.get(i + 2).filter(|s| s.what == What::Text) {
                out.push(Import {
                    spec: spec.text,
                    names: Vec::new(),
                    at: i,
                });
            }
            i += 1;
            continue;
        }
        let re_export = t[i].word("export") && next.is_some_and(|n| n.is("{") || n.is("*") || n.word("type"));
        if !(t[i].top && (t[i].word("import") || re_export)) {
            i += 1;
            continue;
        }
        let from = (i + 1..t.len().min(i + 400))
            .take_while(|&j| !t[j].is(";") && !t[j].is("="))
            .find(|&j| t[j].what == What::Text && (j == i + 1 || t[j - 1].word("from")));
        let Some(end) = from else {
            i += 1;
            continue;
        };
        let mut names = Vec::new();
        let mut j = i + 1;
        while j < end {
            let name = t[j];
            let star = name.is("*");
            if name.what != What::Word && !star || name.word("from") || name.word("type") && !t[j + 1].is(",") && !t[j + 1].is("}") {
                j += 1;
                continue;
            }
            if t[j + 1].word("as") && j + 2 < end {
                names.push((name.text, t[j + 2].text));
                j += 3;
            } else {
                names.push((name.text, name.text));
                j += 1;
            }
        }
        out.push(Import {
            spec: t[end].text,
            names,
            at: i,
        });
        t[i..=end].iter_mut().for_each(|t| t.what = What::Import);
        i = end + 1;
    }
    out
}

const NOT_NAMES: [&str; 18] = [
    "class",
    "interface",
    "object",
    "fun",
    "func",
    "var",
    "let",
    "val",
    "struct",
    "enum",
    "in",
    "of",
    "is",
    "extends",
    "implements",
    "const",
    "function",
    "mut",
];

fn defines(t: &[Token], i: usize, family: Family) -> Option<Kind> {
    use Kind::*;
    // `data class`, but not a class under `package shop.data`.
    let before = i.checked_sub(1).filter(|_| !t[i].first).map_or("", |j| t[j].text);
    if t[i].what != What::Word || matches!(before, "." | "@") {
        return None;
    }
    let abstract_type = || if before == "abstract" { Contract } else { Class };
    let kind = match (t[i].text, family) {
        ("class", Family::Jvm) if matches!(before, "data" | "enum" | "annotation") => Data,
        ("class", _) => abstract_type(),
        ("interface", _) | ("protocol", Family::Swift) | ("trait", Family::Rust | Family::Jvm) => Contract,
        ("struct", Family::Rust | Family::Swift | Family::CSharp | Family::C)
        | ("actor", Family::Swift)
        | ("object", Family::Jvm)
        | ("trait", Family::Php)
        | ("module", Family::Ruby)
        | ("mixin", Family::Dart) => Class,
        ("enum", _)
        | ("record", Family::Jvm | Family::CSharp)
        | ("typealias", Family::Jvm | Family::Swift)
        | ("typedef", Family::Dart)
        | ("type", Family::Js | Family::Rust) => Data,
        ("type", Family::Go) if t.get(i + 2).is_some_and(|n| n.word("interface")) => Contract,
        ("type", Family::Go) => Class,
        ("function", Family::Js | Family::Php)
        | ("fun", Family::Jvm)
        | ("func", Family::Swift | Family::Go)
        | ("def", Family::Python)
        | ("fn", Family::Rust)
            if t[i].top =>
        {
            Func
        }
        ("const" | "let" | "var", Family::Js)
        | ("val" | "var", Family::Jvm)
        | ("let" | "var", Family::Swift)
        | ("const" | "var", Family::Go)
        | ("const" | "static", Family::Rust)
            if t[i].top =>
        {
            Value
        }
        _ => return None,
    };
    Some(kind)
}

type Definitions<'a> = (Vec<Def<'a>>, Vec<(&'a str, &'a str)>);

fn definitions<'a>(t: &[Token<'a>], family: Family) -> Definitions<'a> {
    let (mut defs, mut bases): Definitions = (Vec::new(), Vec::new());
    for i in 0..t.len() {
        if family == Family::Rust && t[i].word("impl") {
            bases.extend(rust_impl(&t[i + 1..]));
            continue;
        }
        let Some(kind) = defines(t, i, family) else { continue };
        let (name, kind) = if kind == Kind::Func {
            let Some((name, on_receiver)) = function_name(&t[i + 1..]) else {
                continue;
            };
            (name, if on_receiver { Kind::Extension } else { kind })
        } else {
            let Some(n) = t.get(i + 1).filter(|n| n.what == What::Word && !NOT_NAMES.contains(&n.text)) else {
                continue;
            };
            (n.text, kind)
        };
        let long_enough = match kind {
            Kind::Class | Kind::Contract | Kind::Data => name.len() >= 3,
            _ => name.len() >= 4,
        };
        if !long_enough && family != Family::Js {
            continue;
        }
        if matches!(kind, Kind::Class | Kind::Contract | Kind::Data) {
            bases.extend(parents(&t[i + 2..], family).into_iter().map(|p| (name, p)));
        }
        let runs = match kind {
            Kind::Class | Kind::Func | Kind::Extension => true,
            Kind::Value => family == Family::Js && holds_function(&t[i + 2..]),
            Kind::Contract | Kind::Data => false,
        };
        defs.push(Def { name, kind, runs });
    }
    (defs, bases)
}

/// Whether a script's `const` is a function or what a call makes (`= () =>`, `= async x =>`,
/// `= memo(…)`), judged by what follows its name.
fn holds_function(t: &[Token]) -> bool {
    let value = t.iter().take(60).take_while(|n| !n.is(";")).position(|n| n.is("="));
    let first = value.and_then(|at| t.get(at + 1));
    first.is_some_and(|n| n.is("(") || n.is("<") || n.what == What::Word && n.text != "new")
}

fn function_name<'a>(t: &[Token<'a>]) -> Option<(&'a str, bool)> {
    let mut name = None;
    let mut on_receiver = false;
    let mut i = 0;
    while let Some(n) = t.get(i).filter(|_| i < 40) {
        match n.what {
            What::Word if NOT_NAMES.contains(&n.text) => return None,
            What::Word => name = Some(n.text),
            _ if n.is("<") => i = closing(t, i, "<", ">"),
            _ if n.is(".") => on_receiver = true,
            _ if n.is("*") || n.is("?") => {}
            _ => break,
        }
        i += 1;
    }
    name.map(|n| (n, on_receiver))
}

fn closing(t: &[Token], at: usize, open: &str, close: &str) -> usize {
    let mut depth = 0;
    for (i, n) in t.iter().enumerate().skip(at) {
        if n.is(open) {
            depth += 1;
        } else if n.is(close) {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
    }
    t.len()
}

fn parents<'a>(t: &[Token<'a>], family: Family) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut listing = false;
    let mut i = 0;
    while let Some(n) = t.get(i).filter(|_| i < 400) {
        if n.is("{") || n.is(";") || n.is("}") || n.is("=") || n.is(":") && family == Family::Python {
            break;
        } else if n.is("(") && family != Family::Python {
            i = closing(t, i, "(", ")");
        } else if n.is("<") && family != Family::Ruby {
            i = closing(t, i, "<", ">");
        } else if n.is(")") || defines(t, i, family).is_some() {
            break;
        } else if n.what == What::Mark {
            listing |= n.is("(") || n.is("<") || n.is(":") && family != Family::Js;
        } else if n.what == What::Word {
            if matches!(n.text, "extends" | "implements" | "with") {
                listing = true;
            } else if listing {
                out.push(n.text);
            }
        }
        i += 1;
    }
    out
}

fn rust_impl<'a>(t: &[Token<'a>]) -> Option<(&'a str, &'a str)> {
    let mut last = None;
    let mut of = None;
    let mut i = 0;
    while let Some(n) = t.get(i).filter(|_| i < 60) {
        if n.is("<") {
            i = closing(t, i, "<", ">");
        } else if n.word("for") {
            of = last.take();
        } else if n.is("{") || n.word("where") {
            break;
        } else if n.what == What::Word {
            last = Some(n.text);
        }
        i += 1;
    }
    Some((last?, of?))
}

const UNKNOWN: u8 = 5;
const TYPES: u8 = 7;

const LAYERS: [(u8, &str); 7] = [
    (
        0,
        "main program server startup bootstrap app appdelegate scenedelegate application route routes router \
         routing urls navigation navigator navgraph navhost coordinator cli cmd module modules",
    ),
    (
        1,
        "middleware middlewares guard guards interceptor interceptors pipe pipes filter filters",
    ),
    (
        2,
        "controller controllers handler handlers resolver resolvers endpoint endpoints consumer consumers listener \
         listeners subscriber processor cron scheduler job jobs worker workers webhook webhooks gateway page pages \
         screen screens activity fragment viewcontroller command commands",
    ),
    (3, "view views component components widget widgets dialog sheet"),
    (
        4,
        "viewmodel viewmodels presenter bloc store stores reducer hook hooks service services usecase usecases \
         interactor manager managers provider providers",
    ),
    (
        6,
        "repository repositories repo dao client clients api adapter adapters datasource query queries network \
         storage cache",
    ),
    (
        TYPES,
        "entity entities model models schema schemas dto dtos type types interface interfaces enum enums constant \
         constants error errors exception exceptions",
    ),
];

/// Of the first layer, the files that set others up: they create a service before the controller
/// that uses it, but a request meets the controller first.
const WIRING: [&str; 9] = [
    "module", "modules", "route", "routes", "router", "routing", "urls", "navgraph", "navhost",
];

fn layer(path: &str) -> (u8, bool) {
    if migration(path) {
        return (TYPES, false);
    }
    if Family::of(path).is_none() {
        let doc = matches!(file_name(path).rsplit('.').next(), Some("md" | "mdx" | "txt" | "rst"));
        return (TYPES + 1 + u8::from(doc), false);
    }
    let of = |name: &str| -> Option<(u8, bool)> {
        let words: Vec<String> = words(name).into_iter().map(|w| w.to_ascii_lowercase()).collect();
        // The longest ending wins: `RewardViewModel` is a view model, not a model.
        (0..words.len()).rev().take(3).rev().find_map(|from| {
            let ending = words[from..].concat();
            LAYERS
                .iter()
                .find(|(_, names)| names.split(' ').any(|n| n == ending))
                .map(|(layer, _)| (*layer, WIRING.contains(&ending.as_str())))
        })
    };
    let stem = subject_stem(path);
    if stem == "index" {
        return (0, true);
    }
    // `app/`, `main/` and `api/` hold every kind of file, so those folders say nothing.
    let folder = |name: &str| of(name).filter(|(layer, _)| (*layer > 0 || name.starts_with("rout")) && name != "api");
    of(stem)
        .or_else(|| path.rsplit('/').skip(1).take(2).find_map(folder))
        .unwrap_or((UNKNOWN, false))
}

/// [`Call::named`] of an interface's implementation: it runs whenever the interface is called.
const IMPLEMENTED: usize = usize::MAX;

#[derive(Clone, Debug)]
struct Call {
    to: usize,
    /// The first place that calls into it, that creates one of its types, and that names it.
    called: Option<usize>,
    built: Option<usize>,
    named: usize,
    via: Option<String>,
}

type Name<'a> = (u16, Family, &'a str);

struct Owners<'a> {
    names: HashMap<Name<'a>, Vec<(usize, Kind)>>,
    modules: HashMap<(u16, &'a str), usize>,
    leaves: HashMap<(u16, &'a str), Vec<(&'a str, usize)>>,
}

impl<'a> Owners<'a> {
    fn new(nodes: &[Node<'a>]) -> Owners<'a> {
        let mut o = Owners {
            names: HashMap::new(),
            modules: HashMap::new(),
            leaves: HashMap::new(),
        };
        for (i, n) in nodes.iter().enumerate() {
            let Some(family) = n.family else { continue };
            for d in &n.defs {
                let owners = o.names.entry((n.repo, family, d.name)).or_default();
                if !owners.iter().any(|(f, _)| *f == i) {
                    owners.push((i, d.kind));
                }
            }
            if family == Family::Js {
                let module = module_path(n.path);
                o.modules.entry((n.repo, module)).or_insert(i);
                o.leaves.entry((n.repo, file_name(module))).or_default().push((module, i));
            }
        }
        // A caller names the interface; when only its implementation changed, that is who runs.
        for (i, n) in nodes.iter().enumerate() {
            let Some(family) = n.family else { continue };
            for &(_, base) in n.bases.iter().filter(|(name, base)| implements(name, base)) {
                o.names.entry((n.repo, family, base)).or_insert_with(|| vec![(i, Kind::Class)]);
            }
        }
        o
    }

    /// The one file that defines `name` for `from`: the nearest when several do, none on a tie.
    fn of(&self, nodes: &[Node], from: usize, name: &str) -> Option<(usize, Kind)> {
        let n = &nodes[from];
        let owners = self.names.get(&(n.repo, n.family?, name))?;
        if let [one] = owners.as_slice() {
            return Some(*one);
        }
        let near = |i: usize| n.path.split('/').zip(nodes[i].path.split('/')).take_while(|(a, b)| a == b).count();
        let best = owners.iter().map(|(i, _)| near(*i)).max()?;
        let mut nearest = owners.iter().filter(|(i, _)| near(*i) == best);
        let one = nearest.next()?;
        nearest.next().is_none().then_some(*one)
    }

    fn module(&self, from: &Node, spec: &str) -> Option<usize> {
        let spec = SCRIPT_ENDINGS.iter().find_map(|e| spec.strip_suffix(e)).unwrap_or(spec);
        if spec.starts_with('.') {
            let mut at: Vec<&str> = from.path.split('/').collect();
            at.pop();
            for part in spec.split('/') {
                match part {
                    "" | "." => {}
                    ".." => {
                        at.pop()?;
                    }
                    p => at.push(p),
                }
            }
            let path = at.join("/");
            return self
                .modules
                .get(&(from.repo, path.strip_suffix("/index").unwrap_or(&path)))
                .copied();
        }
        let own = ["@/", "~/", "src/"].iter().find_map(|p| spec.strip_prefix(p));
        let tail = match own {
            Some(t) => t,
            None if spec.starts_with('@') => spec.split_once('/')?.1,
            None => spec,
        };
        if own.is_none() && !tail.contains('/') {
            return None;
        }
        let ends = |path: &str| path.strip_suffix(tail).is_some_and(|head| head.is_empty() || head.ends_with('/'));
        let mut found = self
            .leaves
            .get(&(from.repo, file_name(tail)))?
            .iter()
            .filter(|(module, _)| ends(module));
        let (_, one) = found.next()?;
        found.next().is_none().then_some(*one)
    }
}

const SCRIPT_ENDINGS: [&str; 8] = [".tsx", ".ts", ".jsx", ".js", ".mjs", ".cjs", ".vue", ".svelte"];

fn module_path(path: &str) -> &str {
    let p = path.rsplit_once('.').map_or(path, |(p, _)| p);
    p.strip_suffix("/index").unwrap_or(p)
}

fn implements(name: &str, base: &str) -> bool {
    const BEFORE: [&str; 9] = ["Default", "Live", "Real", "Http", "Remote", "Prisma", "Sql", "Room", "Main"];
    const AFTER: [&str; 5] = ["Impl", "Implementation", "Live", "Default", "Imp"];
    base.strip_prefix('I') == Some(name)
        || name.strip_suffix(base).is_some_and(|p| BEFORE.contains(&p))
        || name.strip_prefix(base).is_some_and(|s| AFTER.contains(&s))
}

fn link(nodes: &[Node]) -> Vec<Vec<Call>> {
    let owners = Owners::new(nodes);
    let mut calls: Vec<Vec<Call>> = (0..nodes.len()).map(|i| calls_of(nodes, i, &owners)).collect();
    // An interface runs its implementation, not the other way round.
    for (i, n) in nodes.iter().enumerate() {
        for (_, base) in &n.bases {
            if let Some((of, Kind::Contract)) = owners.of(nodes, i, base).filter(|(of, _)| *of != i) {
                calls[i].retain(|c| c.to != of);
                if !calls[of].iter().any(|c| c.to == i) {
                    calls[of].push(Call {
                        to: i,
                        called: None,
                        built: None,
                        named: IMPLEMENTED,
                        via: None,
                    });
                }
            }
        }
    }
    for (n, c) in nodes.iter().zip(&mut calls) {
        c.sort_by_key(|c| {
            let layer = if n.wiring { nodes[c.to].layer } else { 0 };
            let at = c.called.or(c.built);
            let rank = match at {
                _ if c.named == IMPLEMENTED => 0,
                Some(_) => 1,
                None => 2,
            };
            (layer, rank, at.unwrap_or(c.named), c.to)
        });
    }
    calls
}

fn calls_of(nodes: &[Node], from: usize, owners: &Owners) -> Vec<Call> {
    let n = &nodes[from];
    let Some(family) = n.family.filter(|_| !n.barrel) else {
        return Vec::new();
    };
    let t = &n.tokens;
    let own: HashSet<&str> = n.defs.iter().map(|d| d.name).collect();
    let mut out: BTreeMap<usize, Call> = BTreeMap::new();

    let mut imported: HashMap<&str, usize> = HashMap::new();
    for i in &n.imports {
        let module = owners.module(n, i.spec).filter(|m| *m != from && !nodes[*m].barrel);
        for &(name, local) in &i.names {
            // Past an index file or an unknown alias, the name itself says which file.
            if let Some(to) = module
                .or_else(|| owners.of(nodes, from, name).map(|(f, _)| f))
                .filter(|to| *to != from)
            {
                imported.insert(local, to);
            }
        }
        if let Some(to) = module {
            out.entry(to).or_insert(Call {
                to,
                called: i.names.is_empty().then_some(i.at),
                built: None,
                named: t.len() + i.at,
                via: None,
            });
        }
    }

    let target = |i: usize| -> Option<(usize, bool)> {
        let w = t[i];
        if w.what != What::Word || own.contains(w.text) {
            return None;
        }
        if family == Family::Js && (n.whole || imported.contains_key(w.text)) {
            let to = *imported.get(w.text)?;
            return (!prev(t, i).is_some_and(|p| p.is("."))).then_some((to, false));
        }
        let (to, kind) = owners.of(nodes, from, w.text).filter(|(to, _)| *to != from)?;
        let dotted = prev(t, i).is_some_and(|p| p.is("."));
        let next = t.get(i + 1);
        let run = next.is_some_and(|x| x.is("(") || x.is("<") || x.is("{") && matches!(family, Family::Jvm | Family::Swift));
        let ok = match kind {
            Kind::Class | Kind::Contract | Kind::Data => true,
            Kind::Extension => dotted && run,
            Kind::Func | Kind::Value => {
                let wanted = kind == Kind::Value && w.text.contains(|c: char| c.is_ascii_uppercase()) || run;
                let through_module = || {
                    let holder = i.checked_sub(2).map_or("", |j| t[j].text);
                    let path = nodes[to].path;
                    holder == subject_stem(path) || path.rsplit('/').nth(1) == Some(holder)
                };
                wanted && (!dotted || matches!(family, Family::Go | Family::Python) && through_module())
            }
        };
        ok.then_some((to, kind == Kind::Func && run || kind == Kind::Extension))
    };

    let mut held: HashMap<&str, usize> = HashMap::new();
    let mut hits: Vec<(usize, usize, bool)> = Vec::new();
    for i in 0..t.len() {
        if let Some((to, run)) = target(i) {
            hits.push((i, to, run));
            if let Some(name) = holder(t, i, n.path, family) {
                held.entry(name.trim_start_matches('$')).or_insert(to);
            }
        }
    }
    // `orders.map(` on a list of orders is the language's method, not the file's.
    let has = |to: usize, method: &str| !nodes[to].whole || nodes[to].tokens.iter().any(|t| t.word(method));
    let first = |place: &mut Option<usize>, i: usize| {
        let sooner = place.is_none_or(|at| i < at);
        if sooner {
            *place = Some(i);
        }
        sooner
    };
    for &(i, to, run) in &hits {
        let call = out.entry(to).or_insert(Call {
            to,
            called: None,
            built: None,
            named: i,
            via: None,
        });
        call.named = call.named.min(i);
        let opened = t.get(i + 1).is_some_and(|x| x.is("("));
        // `<OrderList` opens an element where no name stands before it (`Array<Order>`).
        let element = family == Family::Js
            && prev(t, i).is_some_and(|p| p.is("<"))
            && prev(t, i - 1).is_none_or(|p| p.what != What::Word || p.text == "return");
        let method = method_at(t, i);
        let called = if let Some(method) = method {
            Some(method).filter(|m| has(to, m))
        } else {
            let function = run || element || family == Family::Js && opened && !prev(t, i).is_some_and(|p| p.word("new") || p.is("@"));
            function.then_some(t[i].text)
        };
        if let Some(name) = called {
            if first(&mut call.called, i) {
                call.via = Some(name.to_owned());
            }
        } else if opened && !prev(t, i).is_some_and(|p| p.is("@")) {
            first(&mut call.built, i);
        }
    }
    for i in 0..t.len() {
        if t[i].what == What::Word
            && let Some(&to) = held.get(t[i].text.trim_start_matches('$'))
            && let Some(method) = method_at(t, i)
            && let Some(call) = out.get_mut(&to)
            && has(to, method)
            && first(&mut call.called, i)
        {
            call.via = Some(method.to_owned());
        }
    }
    out.into_values().collect()
}

fn prev<'t, 'a>(t: &'t [Token<'a>], i: usize) -> Option<&'t Token<'a>> {
    i.checked_sub(1).map(|j| &t[j])
}

fn holder<'a>(t: &[Token<'a>], i: usize, path: &str, family: Family) -> Option<&'a str> {
    let word = |j: usize| t.get(j).filter(|w| w.what == What::Word).map(|w| w.text);
    if (path.ends_with(".java") || matches!(family, Family::CSharp | Family::Dart | Family::Php | Family::C))
        && let Some(name) = word(i + 1).filter(|w| !matches!(*w, "extends" | "implements" | "with"))
    {
        return Some(name);
    }
    let mut j = i.checked_sub(1)?;
    if family == Family::Go {
        if t[j].is("*") {
            j = j.checked_sub(1)?;
        }
        return word(j).filter(|w| !matches!(*w, "type" | "return" | "func" | "var" | "range"));
    }
    for _ in 0..6 {
        if t[j].is(":") || t[j].is("=") || t[j].word("by") {
            let mut k = j.checked_sub(1)?;
            while t[k].is("?") || t[k].is("!") {
                k = k.checked_sub(1)?;
            }
            return word(k);
        }
        if t[j].is(";") || t[j].is("{") || t[j].is("}") || t[j].is(",") || t[j].is(")") {
            return None;
        }
        j = j.checked_sub(1)?;
    }
    None
}

fn method_at<'a>(t: &[Token<'a>], i: usize) -> Option<&'a str> {
    let mut j = i + 1;
    while t.get(j).is_some_and(|x| x.is("?") || x.is("!")) {
        j += 1;
    }
    let mark = |j: usize, m: &str| t.get(j).is_some_and(|x| x.is(m));
    j += match () {
        () if mark(j, ".") => 1,
        () if mark(j, ":") && mark(j + 1, ":") || mark(j, "-") && mark(j + 1, ">") => 2,
        () => return None,
    };
    let name = t.get(j).filter(|w| w.what == What::Word)?;
    ["(", "<", "{"].iter().any(|m| mark(j + 1, m)).then_some(name.text)
}

/// Walks each flow from its entry, a file's calls before the next call of its caller; the types a
/// flow meets follow it. Files with no calls either way come last, by layer.
fn walk(nodes: &[Node], calls: &[Vec<Call>]) -> Vec<Placed> {
    let mut callers = vec![0usize; nodes.len()];
    for c in calls.iter().flatten() {
        callers[c.to] += 1;
    }
    let shape = |i: usize| nodes[i].data && !calls[i].iter().any(|c| c.named == IMPLEMENTED);
    let linked = |i: usize| callers[i] > 0 || !calls[i].is_empty();
    let mut by_layer: Vec<usize> = (0..nodes.len()).collect();
    by_layer.sort_by_key(|&i| (nodes[i].layer, i));
    // Files nothing calls start a flow; then what is left is in a loop, entered at its first layer.
    let uncalled = by_layer.iter().copied().filter(|&i| callers[i] == 0 && linked(i));
    let looped = by_layer.iter().copied().filter(|&i| callers[i] > 0);

    let mut seen = vec![false; nodes.len()];
    let mut out = Vec::with_capacity(nodes.len());
    for entry in uncalled.chain(looped) {
        if seen[entry] {
            continue;
        }
        let mut step = 0;
        let mut shapes: Vec<(usize, Step)> = Vec::new();
        let mut stack: Vec<(usize, u32, Option<usize>, Option<String>)> = vec![(entry, 0, None, None)];
        loop {
            while let Some((i, depth, from, via)) = stack.pop() {
                if std::mem::replace(&mut seen[i], true) {
                    continue;
                }
                let place = Step {
                    entry,
                    step: 0,
                    depth,
                    from,
                    via,
                };
                if shape(i) && i != entry {
                    shapes.push((i, Step { depth: 1, ..place }));
                    continue;
                }
                step += 1;
                out.push(Placed {
                    file: i,
                    step: Some(Step { step, ..place }),
                });
                stack.extend(calls[i].iter().rev().map(|c| (c.to, depth + 1, Some(i), c.via.clone())));
            }
            if shapes.is_empty() {
                break;
            }
            let (i, place) = shapes.remove(0);
            step += 1;
            out.push(Placed {
                file: i,
                step: Some(Step { step, ..place }),
            });
            stack.extend(calls[i].iter().rev().map(|c| (c.to, 2, Some(i), c.via.clone())));
        }
    }
    out.extend(by_layer.iter().filter(|&&i| !linked(i)).map(|&file| Placed { file, step: None }));
    out
}
