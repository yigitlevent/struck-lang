//! The design pages in `docs/design/` are the language reference. These
//! tests keep them reachable and timeless: every link between pages leads to
//! a page and a heading, every section the code cites exists, no page links
//! to a plan, the roadmap or a draft, no page says when something happens,
//! the introduction lists every page, and `docs/SUMMARY.md` lists the docs
//! site's pages.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

fn design_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/design")
}

fn files_with(folder: &Path, extensions: &[&str], files: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(folder)
        .expect("the folder is readable")
        .map(|entry| entry.expect("the entry is readable").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files_with(&path, extensions, files);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extensions.contains(&extension))
        {
            files.push(path);
        }
    }
}

/// The pages of the reference: every Markdown file under `docs/design/`.
fn design_pages() -> Vec<PathBuf> {
    let mut pages = Vec::new();
    files_with(&design_root(), &["md"], &mut pages);
    pages
}

/// The pages of the docs site, which `docs/book.toml` builds:
/// the entry page, the changelog, the book, and the design pages.
fn site_pages() -> Vec<PathBuf> {
    let docs = design_root()
        .parent()
        .expect("docs/ holds design/")
        .to_path_buf();
    let mut pages = vec![docs.join("introduction.md"), docs.join("changelog.md")];
    files_with(&docs.join("book"), &["md"], &mut pages);
    pages.extend(design_pages());
    pages
}

/// The roadmap's pages. They are on the docs site, and they are not design
/// pages: they change all the time, and no design page links one.
fn roadmap_pages() -> Vec<PathBuf> {
    let docs = design_root()
        .parent()
        .expect("docs/ holds design/")
        .to_path_buf();
    let mut pages = Vec::new();
    files_with(&docs.join("roadmap"), &["md"], &mut pages);
    pages
}

fn file_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("the name is text")
}

fn shown(path: &Path) -> String {
    path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap_or(path)
        .display()
        .to_string()
}

/// The lines of a page outside fenced code blocks, with their numbers.
fn prose_lines(text: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut fenced = false;
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            lines.push((index + 1, line));
        }
    }
    lines
}

/// A line without its inline code spans.
fn without_code_spans(line: &str) -> String {
    line.split('`').step_by(2).collect::<Vec<_>>().join(" ")
}

/// The targets of the Markdown links on a line: the text between `](` and `)`.
fn link_targets(line: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find("](") {
        rest = &rest[at + 2..];
        let Some(end) = rest.find(')') else { break };
        targets.push(&rest[..end]);
        rest = &rest[end..];
    }
    targets
}

fn is_outside_link(target: &str) -> bool {
    target.starts_with("http://") || target.starts_with("https://") || target.starts_with("mailto:")
}

/// `folder/../page.md` without the `..`, so that a link's target can be
/// compared with a page's path.
fn normalized(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => {}
            other => result.push(other),
        }
    }
    result
}

/// The text of a heading line, without its `#` marks.
fn heading_text(line: &str) -> Option<&str> {
    let text = line.trim_start_matches('#');
    (text.len() < line.len() && text.starts_with(' ')).then(|| text.trim())
}

/// The anchor a Markdown viewer gives a heading: lower case, spaces as
/// hyphens, and nothing but letters, digits, hyphens and underscores.
fn anchor_of(heading: &str) -> String {
    heading
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

fn anchors_of(text: &str) -> BTreeSet<String> {
    prose_lines(text)
        .into_iter()
        .filter_map(|(_, line)| heading_text(line))
        .map(anchor_of)
        .collect()
}

/// A name as the code cites it and as a page writes it, made comparable:
/// no code marks, no section number in front, no closing punctuation.
fn label(text: &str) -> String {
    let text = text.replace('`', "");
    let mut text = text.trim();
    if let Some(rest) = text.strip_prefix('§') {
        text = rest
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')
            .trim();
    }
    text.trim_end_matches(['.', ':']).to_lowercase()
}

/// The names a page can be cited by: its headings and its bold lead-ins.
fn labels_of(text: &str) -> BTreeSet<String> {
    let mut labels = BTreeSet::new();
    for (_, line) in prose_lines(text) {
        if let Some(heading) = heading_text(line) {
            labels.insert(label(heading));
        }
        for bold in line.split("**").skip(1).step_by(2) {
            labels.insert(label(bold));
        }
    }
    labels
}

/// The folder of design document `number` (`"04"` gives `04-compiler/`).
fn document_folder(number: &str) -> Option<PathBuf> {
    fs::read_dir(design_root())
        .expect("the folder is readable")
        .map(|entry| entry.expect("the entry is readable").path())
        .find(|path| path.is_dir() && file_name(path).starts_with(&format!("{number}-")))
}

/// The pages of section `section` in `folder`: the file or subfolder named
/// `<section>-…`, or for a top-level section (`§06`) every `6.…` entry.
fn section_pages(folder: &Path, section: &str) -> Vec<PathBuf> {
    let mut pages = Vec::new();
    let mut entries = vec![folder.to_path_buf()];
    while let Some(entry) = entries.pop() {
        for path in fs::read_dir(&entry)
            .expect("the folder is readable")
            .map(|entry| entry.expect("the entry is readable").path())
        {
            let name = file_name(&path).to_string();
            let named = name.starts_with(&format!("{section}-"))
                || name.starts_with(&format!("{section}."));
            if named && path.is_dir() {
                files_with(&path, &["md"], &mut pages);
            } else if named {
                pages.push(path);
            } else if path.is_dir() {
                entries.push(path);
            }
        }
    }
    pages
}

/// One citation of the design in a comment or message: `02 §06.01`,
/// `04 §11.01 "Check time"` or `06 "Formatting"`.
struct Citation {
    document: String,
    section: Option<String>,
    name: Option<String>,
    /// A `§` followed by words, not a number: sections are cited by number.
    unnumbered: bool,
}

fn quoted(text: &str) -> Option<String> {
    let rest = text.strip_prefix('"')?;
    rest.find('"').map(|end| rest[..end].to_string())
}

fn citations(line: &str) -> Vec<Citation> {
    let mut found = Vec::new();
    let bytes = line.as_bytes();
    for at in 0..bytes.len().saturating_sub(3) {
        let starts = bytes[at] == b'0'
            && (b'1'..=b'7').contains(&bytes[at + 1])
            && bytes[at + 2] == b' '
            && !(at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'.'));
        if !starts {
            continue;
        }
        let document = line[at..at + 2].to_string();
        let rest = &line[at + 3..];
        if let Some(after) = rest.strip_prefix('§') {
            let section: String = after
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let name = quoted(after[section.len()..].trim_start());
            let section = section.trim_end_matches('.').to_string();
            found.push(Citation {
                document,
                unnumbered: section.is_empty(),
                section: (!section.is_empty()).then_some(section),
                name,
            });
        } else if let Some(name) = quoted(rest) {
            found.push(Citation {
                document,
                section: None,
                name: Some(name),
                unnumbered: false,
            });
        }
    }
    found
}

/// Why a citation leads nowhere, or `None` when it leads to a page.
fn problem_with(citation: &Citation) -> Option<String> {
    if citation.unnumbered {
        return Some("cite the section by its number".to_string());
    }
    let Some(folder) = document_folder(&citation.document) else {
        return Some(format!("no design document {}", citation.document));
    };
    let pages = match &citation.section {
        Some(section) => section_pages(&folder, section),
        None => {
            let mut pages = Vec::new();
            files_with(&folder, &["md"], &mut pages);
            pages
        }
    };
    if pages.is_empty() {
        return Some(format!("no such section in {}", shown(&folder)));
    }
    let name = citation.name.as_ref()?;
    let wanted = label(name);
    let has_name = pages.iter().any(|page| {
        labels_of(&fs::read_to_string(page).expect("the page is text")).contains(&wanted)
    });
    (!has_name).then(|| format!("no heading \"{name}\" there"))
}

#[test]
fn rejects_design_links_to_plans_and_the_roadmap() {
    let mut found = Vec::new();
    for page in site_pages() {
        let text = fs::read_to_string(&page).expect("the page is text");
        for (number, line) in prose_lines(&text) {
            for target in link_targets(line) {
                if target.contains("plan/") || target.contains("roadmap") {
                    found.push(format!("{}:{number}: {target}", shown(&page)));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "plans and the roadmap change all the time; a design page links neither:\n{}",
        found.join("\n")
    );
}

#[test]
fn accepts_every_design_link() {
    let mut found = Vec::new();
    for page in site_pages() {
        let text = fs::read_to_string(&page).expect("the page is text");
        for (number, line) in prose_lines(&text) {
            for target in link_targets(&without_code_spans(line)) {
                if is_outside_link(target) || target.is_empty() {
                    continue;
                }
                let (path, anchor) = target.split_once('#').unwrap_or((target, ""));
                let file = if path.is_empty() {
                    page.clone()
                } else {
                    normalized(&page.parent().expect("a page has a folder").join(path))
                };
                if !file.exists() {
                    found.push(format!("{}:{number}: {target}: no such file", shown(&page)));
                } else if !anchor.is_empty() && file.is_file() {
                    let target_text = fs::read_to_string(&file).expect("the page is text");
                    if !anchors_of(&target_text).contains(anchor) {
                        found.push(format!(
                            "{}:{number}: {target}: no such heading",
                            shown(&page)
                        ));
                    }
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "these links lead nowhere:\n{}",
        found.join("\n")
    );
}

#[test]
fn accepts_every_cited_section() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for folder in ["src", "stl", "runtime", "tests", "editors"] {
        files_with(
            &root.join(folder),
            &["rs", "sr", "srd", "c", "h", "ts", "md"],
            &mut files,
        );
    }
    files.push(root.join("AGENTS.md"));
    files.retain(|file| {
        !file.components().any(|part| {
            matches!(
                part.as_os_str().to_str(),
                Some("fixtures" | "node_modules" | "out")
            )
        })
    });
    let mut found = Vec::new();
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            for citation in citations(line) {
                if let Some(problem) = problem_with(&citation) {
                    found.push(format!(
                        "{}:{}: {problem}: {}",
                        shown(&file),
                        index + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "{} citations of the design lead nowhere:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn rejects_time_words_in_design_pages() {
    let words = [
        "today",
        "tomorrow",
        "yesterday",
        "yet",
        "currently",
        "shipped",
        "for now",
        "until then",
        "at the moment",
        "so far",
        "no longer",
        "in the future",
        "proposed",
        "proposal",
        "planned",
        "nowadays",
        "soon",
        "eventually",
        "already",
    ];
    let mut found = Vec::new();
    for page in design_pages() {
        // The version history says when each change came: it is the one
        // page about time.
        if file_name(&page).ends_with("changelog.md") {
            continue;
        }
        let text = fs::read_to_string(&page).expect("the page is text");
        for (number, line) in prose_lines(&text) {
            let line = without_code_spans(line).to_lowercase();
            for word in words {
                let whole = line.match_indices(word).any(|(at, _)| {
                    let before = line[..at].chars().next_back();
                    let after = line[at + word.len()..].chars().next();
                    !before.is_some_and(char::is_alphanumeric)
                        && !after.is_some_and(char::is_alphanumeric)
                });
                if whole {
                    found.push(format!("{}:{number}: \"{word}\"", shown(&page)));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "a design page states the design, never when a thing was or will be built:\n{}",
        found.join("\n")
    );
}

#[test]
fn accepts_every_page_in_the_table_of_contents() {
    let intro = design_root().join("00-intro.md");
    let text = fs::read_to_string(&intro).expect("docs/design/00-intro.md exists");
    let listed: BTreeSet<PathBuf> = prose_lines(&text)
        .into_iter()
        .flat_map(|(_, line)| link_targets(line))
        .filter(|target| !is_outside_link(target))
        .map(|target| target.split_once('#').map_or(target, |(path, _)| path))
        .map(|path| normalized(&design_root().join(path)))
        .collect();
    let missing: Vec<String> = design_pages()
        .into_iter()
        .filter(|page| *page != intro && !listed.contains(page))
        .map(|page| shown(&page))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/design/00-intro.md lists every page; these are missing:\n{}",
        missing.join("\n")
    );
}

#[test]
fn accepts_every_page_in_the_site_summary() {
    let docs = design_root()
        .parent()
        .expect("docs/ holds design/")
        .to_path_buf();
    let summary = docs.join("SUMMARY.md");
    let text = fs::read_to_string(&summary).expect("docs/SUMMARY.md exists");
    let listed: BTreeSet<PathBuf> = link_targets(&text)
        .into_iter()
        .map(|target| normalized(&docs.join(target)))
        .collect();
    let site: BTreeSet<PathBuf> = site_pages().into_iter().chain(roadmap_pages()).collect();
    let missing: Vec<String> = site.difference(&listed).map(|page| shown(page)).collect();
    let extra: Vec<String> = listed.difference(&site).map(|page| shown(page)).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "docs/SUMMARY.md lists the site's pages and nothing else (no plan);\nmissing:\n{}\nnot site pages:\n{}",
        missing.join("\n"),
        extra.join("\n")
    );
}

#[test]
fn accepts_the_site_highlighting_keywords() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lexer = fs::read_to_string(root.join("src/lexer/helpers.rs")).expect("the lexer is text");
    let lexed: BTreeSet<&str> = lexer
        .lines()
        .filter_map(|line| line.trim().strip_prefix("(\""))
        .filter_map(|rest| rest.split_once("\", Keyword::"))
        .map(|(spelling, _)| spelling)
        .collect();
    let script =
        fs::read_to_string(root.join("docs/struck-highlight.js")).expect("the script is text");
    let list = script
        .split_once("var KEYWORDS =")
        .and_then(|(_, rest)| rest.split_once(';'))
        .map(|(list, _)| list)
        .expect("docs/struck-highlight.js has `var KEYWORDS = ...;`");
    let highlighted: BTreeSet<&str> = list
        .split('"')
        .skip(1)
        .step_by(2)
        .flat_map(str::split_whitespace)
        .collect();
    assert!(
        !lexed.is_empty(),
        "no keywords read from src/lexer/helpers.rs"
    );
    assert!(
        lexed == highlighted,
        "docs/struck-highlight.js highlights the lexer's keywords;\nmissing: {:?}\nnot keywords: {:?}",
        lexed.difference(&highlighted).collect::<Vec<_>>(),
        highlighted.difference(&lexed).collect::<Vec<_>>()
    );
}
