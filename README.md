# Rain

[How Rain works](docs/overview.html) · [Architecture guide and schema explorer](docs/architecture/index.html) · [Performance findings and decisions](docs/architecture/comparison.html#findings) · [Interactive benchmarks](docs/architecture/comparison.html#window) · Open the HTML locally in a browser.

[Long-running sessions, TigerStyle and Turso experiments](docs/architecture/long-running.md) · [Adversarial review and results](docs/architecture/adversarial-pass.md)

Rain is a native desktop app for reviewing Git diffs, written in Rust on [Rune](https://github.com/anomalyco/rune).
It runs `git diff`, draws million-line diffs and saves your threads, viewed files and review rounds in a session.

- **Overview** lets you read the same review at two levels. Choose **Brief** for what changed and how it
  works, or **Detailed** for the reasoning, cited code, gaps in coverage and checks to run.
- **Changes** groups files in review order, separating tests, moves, formatting and generated files.
  Comment on a selection, a file or the whole change. Ask a question to get an agent's answer in the thread.
- **Map** shows architecture, data flow and data models when the agent supplies diagrams. Expand a preview
  from Overview to explore the graph, see which files you've reviewed or play an animation.
- **Tour** walks through the cited lines in the diff. At the end, it links to files the tour skipped.

An agent can drive a running window over [HTTP or the CLI](docs/agent.md). Rain also serves
difit's comment routes, so tooling written for difit can read comments back unchanged
([docs/compat.md](docs/compat.md)). A ready-to-copy Claude Code skill that drives Rain lives in
[skills/rain/](skills/rain/).

## Download

Windows x64: grab `Rain-<version>-windows-x64.zip` from [Releases](../../releases/latest), unzip, and run `Rain.exe`
(or put it on your `PATH`). The build isn't code-signed yet, so Windows SmartScreen may warn on the first run: choose
**More info → Run anyway**. Check the download against the `.sha256` file beside it. Other platforms: build from
source below.

## Build and run

Rust 1.99.1 (pinned in `rust-toolchain.toml`), Windows + MSVC. Rune is a git dependency pinned to one revision.

```powershell
cargo build --release -p rain                          # target\release\Rain.exe (thin LTO, stripped)
cargo build --profile quick -p rain                    # target\quick\Rain.exe, faster optimised dev build
cargo run -p rain --features design-mode -- HEAD       # with Design Mode, the developer inspector (docs/design-mode.md)
cargo run -p rain -- <target> <base> --merge-base      # review <target> against its merge base with <base>
cargo run -p rain -- HEAD                              # the last commit
cargo run -p rain -- .                                 # all uncommitted changes (also: working, staged)
cargo run -p rain -- HEAD <base> --repo <dir> --repo <dir2>   # one window over several repositories
cargo run -p rain -- --fixture fixtures/m.patch        # a .patch file instead of git
cargo run -p rain -- https://github.com/<owner>/<repo>/pull/<n>   # a pull request, from inside a clone of it
```

A pull request link fetches the PR's head and base into the clone you run it in (under `refs/rain/pr/<n>/`) and
reviews the head against their merge base, in session `<repo>-pr-<n>`. With the GitHub CLI logged in (`gh auth
login`), its review threads, replies, conversation and review summaries come in too; opening it again adds only what
is new. Without `gh` the diff still opens, without the comments. Comment authors show their GitHub pictures (your
own comments show yours, from `gh`), fetched in the background and cached; until one arrives, or offline, a card
shows the author's initial.

`<target>` is a commit-ish (or `.`, `working`, `staged`); `<base>` defaults to the target's parent. Useful flags:
`--session <id>` (threads and viewed state persist per session; a window already serving it is reused),
`--background` (print `{"port","url","pid"}` and exit), `--include-untracked`, `--ignore-whitespace`,
`--context <n>`, `--goto <repo>/<path>:<line>`, `--clean`. `rain open --last` reopens the most recent session.
`Rain.exe --help` lists every subcommand (`comment`, `brief`, `triage`, `note`, `overview`, `watch`, `review`, …).

Rune's headless tools are available in the default debug build. The first command saves a preview of
the sample review without opening a window.

```powershell
cargo run -p rain -- --fixture crates/rain-app/fixtures/story.patch --scene overview --theme light --snap out.png
cargo run -p rain -- --list-scenes
cargo run -p rain -- --tree
```

Try `peek`, `selection-composer`, `tour-step` or `tour-end` in place of `overview`. For the `map` scene, add
`--overview fixtures/overview/sample-overview-schema.json`. The example scenes use default settings.
Choose a theme with `--theme dark|light|everforest|gruvbox-hard|gruvbox-medium`. `RUNE_GPU_LOG=1` prints
the adapter and backend.

## Settings

`%LOCALAPPDATA%\Rain\settings.json`, written by the window (theme, layout and the rest are also in the palette,
`Ctrl+K`). Sessions live in `%LOCALAPPDATA%\Rain\sessions\`. On macOS the folder is
`~/Library/Application Support/Rain`.

```json
{
  "theme": "system",
  "layout": "split",
  "density": "compact",
  "codeSize": "M",
  "editor": "code --goto \"{path}:{line}\"",
  "ask": { "enabled": true, "command": "claude -p --output-format text --allowedTools Read,Grep,Glob --add-dir {repos}" }
}
```

| Key | Values |
|---|---|
| `theme` | `system` (default; follows the OS), `light`, `dark`, `everforest`, `gruvbox-hard`, `gruvbox-medium`. An unknown value falls back to `system`. Pick one live under `⋯` › Appearance › Theme or with `Theme:` in the palette; Toggle theme flips between light and dark |
| `layout` | `split` (default; falls back to unified when a side is too narrow, and says so), `auto` (the same, silently), `unified` |
| `density` | `compact` (default), `comfortable` |
| `smartSort` | `false` (default; changes by risk), `true` (Smart sort: changes in the order the code runs) |
| `codeSize` | `S`, `M` (default), `L` |
| `editor` | open-in-editor command with `{path}` and `{line}` |
| `ask` | the local command that answers questions when no agent is attached (prompt on stdin, answer on stdout); `redact` globs are never sent |

## Using the window

Use the file list on the left to filter the review. In the reader, switch between **Overview** and
**Changes** with `o`. Click an underlined filename in the prose to preview the code, or use Ctrl+click
(Cmd+click on macOS) to jump straight to it. For a citation below a section or Tour step, hover to
preview and click to jump. In Map, select a node to see links to its files. Rain leaves references it
cannot match to the diff as plain text.

Smart sort (the flow button on Real changes, or `⋯`) lists the changes in the order the code runs: the entry
point, such as a route, controller or screen, then each file it calls in call order, then the types they share.
Each flow has a heading, and a file sits indented under its caller; hover to see which call leads to it. Files
that no other changed file calls come last. Rain finds the calls by name, without an agent, in JavaScript and
TypeScript, Kotlin, Java, Scala, Swift, C#, Go, Python, Rust, PHP, Ruby, Dart and C-family code. It does not see
a call that passes through an unchanged file.

In Changes, select code and press `c` to comment or `?` to ask a question. The editor opens below the
selection, on the selected side in split view. Press Ctrl+Enter to send or Esc to keep a draft.
You can also discuss Overview sections, Map nodes and notes.

These are the default Vim shortcuts. See [Keys](docs/keys.md) for other profiles and keyboard navigation.

| Key | Does |
|---|---|
| `j`/`k`, `n`/`p`, `]`/`[` | line, hunk, file |
| `h`/`l`, `w`/`b`/`e`, `W`/`B`, `0`/`^`/`$` | Vim motions on the block cursor: character, word, WORD, line start / first non-blank / end |
| `gg`/`G`, `f`/`t` + char, `;`/`,`, `Ctrl+D`/`Ctrl+U` | first/last line of the file (`5G`: line 5), find in the line and repeat, half a page; counts work (`3w`, `5j`) |
| `v` / `V`, then `y` / `c` / `?` / `Esc` | visual (characters / lines): yank, comment, ask, leave; `yy` yanks the line |
| `J`/`K`, `Alt+←`/`Alt+→` | next/previous list section; jump history |
| `Space` / `Shift+Space` / `Shift+A` / `u` | viewed + next / toggle viewed / accept the file's group / undo the last accept |
| `i` | next thread waiting on you |
| `c`, `?`, `r`, `a x d` | comment, question, reply, Agree / Dismiss (reason) / Defer |
| `C`, `m`, `o`, `T` | Conversation, Map, Overview ↔ Changes, Tour |
| `}`/`{`, `H` | next/previous Map view; fold or open Verify by hand |
| `s` / `Shift+S` / `Ctrl+B` / `Shift+Esc` | split ↔ unified / stream ↔ one at a time / list ↔ rail / zoom and restore |
| `Ctrl+L` / `Ctrl+Shift+L` | filter files / clear the filter |
| `Ctrl+P` / `Ctrl+K` | picker / palette |
| `z` / `E` | show the current file whole / open every file's context |
| `/`, `Shift+Y`, `Ctrl+O` | find, copy `<repoId>/<path>:<line>`, open in the editor |
| `Shift+R`, `Shift+F`, `F1`, `Ctrl+Shift+D`, `Esc` | reload in place, Finish review, keyboard sheet, density, close the top layer |

## Layout

| Path | What |
|---|---|
| `crates/rain-core` | data model: diff arena, comments/threads, session, overview, tags, launch, keymap, fuzzy matching (neo_frizbee, MIT; scoring adapted from fff, MIT) |
| `crates/rain-git` | git CLI driver + streaming unified-diff parser |
| `crates/rain-diffview` | virtual diff view (vendored from rune-kit, MIT; see `VENDORED.md`) |
| `crates/rain-syntax` | syntect + two-face highlighting |
| `crates/rain-comments` | session store, import/export formats, thread UI |
| `crates/rain-tree` | file tree, viewed checkboxes, tag filter, file icons (Material Icon Theme, MIT) |
| `crates/rain-diagram` | the Map: architecture / data-flow / data-model diagrams |
| `crates/rain-lab` | animated diagrams for tours, flowcharts, field lineage and performance comparisons |
| `crates/rain-triage` | deterministic triage: groups with reasons, reading order (by risk or by code flow), facts |
| `crates/rain-overview` | overview validation, coverage, tags, chapters, Brief check and tour steps |
| `crates/rain-ask` | runs the local command that answers questions |
| `crates/rain-server` | difit-compatible HTTP routes plus the agent routes |
| `crates/rain-cli` | CLI: open/reuse/`--last`, background handshake, every agent subcommand |
| `crates/rain-app` | the Rune window |
| `crates/rain` | the `Rain.exe` binary (its `build.rs` embeds the icon and version info) |
| `assets/icon` | `rain.svg`, `rain-small.svg` and the generated `rain.ico` |
| `xtask` | fixture and icon generator |

## Development

```powershell
pwsh scripts/gates.ps1          # fmt --check, clippy -D warnings and test (each with and without Design Mode), build --release
pwsh scripts/gates.ps1 -Perf    # plus the #[ignore] release perf tests
cargo xtask fixtures --tier s   # regenerate fixtures/s.patch (also: m, l, xl)
cargo xtask icon                # rebuild assets/icon/rain.ico from the SVGs
```

Why Rain is built the way it is, each choice pinned by a test: [docs/decisions.md](docs/decisions.md).

Fixture tiers write a seeded scratch repo to `fixtures/gen/<tier>/` (ignored); `s` and `m` are also copied to
`fixtures/s.patch` and `fixtures/m.patch`. The sample code in the fixtures is synthetic.

## License

Copyright (C) 2026 Sumit Patel.

Rain is licensed under the GNU Affero General Public License, version 3 only (`AGPL-3.0-only`); see
[LICENSE](LICENSE).

`crates/rain-diffview` is vendored and adapted from rune-kit (part of [Rune](https://github.com/anomalyco/rune))
and stays under the MIT license, Copyright (c) 2026 Anomaly; see
[crates/rain-diffview/LICENSE-rune](crates/rain-diffview/LICENSE-rune) and
[crates/rain-diffview/VENDORED.md](crates/rain-diffview/VENDORED.md).

The file and folder icons in `crates/rain-tree/assets/file-icons` come from the
[Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme) (commit `3929c548`), and
`crates/rain-tree/src/material.rs` ports its file name and extension rules for them. They stay under the MIT
license, Copyright (c) 2025 Material Extensions; see
[crates/rain-tree/assets/file-icons/LICENSE](crates/rain-tree/assets/file-icons/LICENSE). The default file and
folder icons are drawn from the theme's generator paths, and the Angular file icons are its recoloured clones of
`angular.svg`, as the theme builds them.

Fuzzy matching (`crates/rain-core/src/fuzzy.rs`) is built on the
[neo_frizbee](https://crates.io/crates/neo_frizbee) crate (0.13.3), MIT, Copyright (c) 2024 Liam Dyer; see
[crates/rain-core/LICENSE-frizbee](crates/rain-core/LICENSE-frizbee). The scoring over it (the file name bonus,
the rules for a line of code) is adapted from [fff](https://github.com/dmtrKovalenko/fff) (commit `9a7b1c8`,
`crates/fff-core/src/score.rs` and `grep/fuzzy_grep.rs`), MIT, Copyright (c) 2025 Dmitriy Kovalenko; see
[crates/rain-core/LICENSE-fff](crates/rain-core/LICENSE-fff).
