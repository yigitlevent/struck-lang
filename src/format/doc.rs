//! The document a file is laid out as, and the printer that turns it into
//! text within 100 columns (06 §15.15).

pub(super) const WIDTH: usize = 100;
pub(super) const INDENT: usize = 2;

/// Whether a group breaks only for a forced line break (a comment), or also
/// when it doesn't fit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Fit {
    Width,
    Never,
}

#[derive(Clone, Debug)]
pub(super) enum Doc {
    Text(String),
    /// A comment after code, ` // …`: printed, but not counted toward the
    /// width.
    Trail(String),
    /// A space on a flat line, a line break on a broken one.
    Line,
    /// Nothing on a flat line, a line break on a broken one.
    Soft,
    /// Always a line break; every group around it breaks.
    Hard,
    /// An empty line.
    Blank,
    /// The first when the enclosing group breaks, the second when it doesn't.
    IfBreak(Box<Doc>, Box<Doc>),
    Indent(Vec<Doc>, bool),
    Group(Vec<Doc>, Fit, bool),
    /// The arms of a `match`, one per line: each on one line when every one
    /// fits after its pattern's last line, otherwise each broken.
    Arms(Vec<Arm>, bool),
}

#[derive(Clone, Debug)]
pub(super) struct Arm {
    /// Comments on their own lines before the arm, each ending in `Hard`.
    pub(super) lead: Vec<Doc>,
    /// The pattern and guard: an or-pattern starts a line for each `|`
    /// (06 §15.15 "`match`"), which breaks neither the arm nor the others.
    pub(super) pattern: Vec<Doc>,
    /// The width of the pattern's last line, where the body starts.
    pub(super) last: usize,
    pub(super) body: Vec<Doc>,
    /// A comment after the arm on its line.
    pub(super) trail: Vec<Doc>,
}

/// Whether the docs hold a forced line break.
pub(super) fn has_hard(docs: &[Doc]) -> bool {
    docs.iter().any(Doc::hard)
}

impl Doc {
    pub(super) fn hard(&self) -> bool {
        match self {
            Doc::Text(text) => text.contains('\n'),
            Doc::Trail(_) | Doc::Line | Doc::Soft => false,
            Doc::Hard | Doc::Blank => true,
            Doc::IfBreak(broken, flat) => broken.hard() || flat.hard(),
            Doc::Indent(_, hard) | Doc::Group(_, _, hard) | Doc::Arms(_, hard) => *hard,
        }
    }

    pub(super) fn indent(docs: Vec<Doc>) -> Doc {
        let hard = has_hard(&docs);
        Doc::Indent(docs, hard)
    }

    pub(super) fn group(docs: Vec<Doc>, fit: Fit) -> Doc {
        let hard = has_hard(&docs);
        Doc::Group(docs, fit, hard)
    }

    pub(super) fn arms(arms: Vec<Arm>) -> Doc {
        let hard = arms
            .iter()
            .any(|arm| has_hard(&arm.body) || has_hard(&arm.trail));
        Doc::Arms(arms, hard)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Flat,
    Break,
}

static HARD: Doc = Doc::Hard;

/// The width of the `| ` that starts every arm.
const ARM_LEAD: usize = 2;

/// Prints `docs` with the first line at column `indent`, the indentation
/// included.
pub(super) fn render(docs: &[Doc], indent: usize) -> String {
    let mut printer = Printer {
        out: String::new(),
        col: 0,
        line_empty: true,
    };
    printer.reindent(indent);
    let mut stack: Vec<(usize, Mode, &Doc)> = docs
        .iter()
        .rev()
        .map(|doc| (indent, Mode::Break, doc))
        .collect();
    while let Some((indent, mode, doc)) = stack.pop() {
        match doc {
            Doc::Text(text) | Doc::Trail(text) => printer.text(text),
            Doc::Line => match mode {
                Mode::Flat => printer.text(" "),
                Mode::Break => printer.hard(indent),
            },
            Doc::Soft => {
                if mode == Mode::Break {
                    printer.hard(indent);
                }
            }
            Doc::Hard => printer.hard(indent),
            Doc::Blank => printer.newline(indent),
            Doc::IfBreak(broken, flat) => {
                let chosen = if mode == Mode::Break { broken } else { flat };
                stack.push((indent, mode, chosen));
            }
            Doc::Indent(docs, _) => {
                for doc in docs.iter().rev() {
                    stack.push((indent + INDENT, mode, doc));
                }
            }
            Doc::Group(docs, fit, hard) => {
                let flat = match mode {
                    Mode::Flat => true,
                    Mode::Break => {
                        !*hard
                            && match fit {
                                Fit::Never => true,
                                Fit::Width => printer.fits(docs, &stack),
                            }
                    }
                };
                let mode = if flat { Mode::Flat } else { Mode::Break };
                for doc in docs.iter().rev() {
                    stack.push((indent, mode, doc));
                }
            }
            Doc::Arms(arms, hard) => {
                let flat = !*hard
                    && arms.iter().all(|arm| {
                        printer.fits_at(
                            printer.col + arm.last,
                            &arm.body,
                            &[(indent, Mode::Break, &HARD)],
                        )
                    });
                let mode = if flat { Mode::Flat } else { Mode::Break };
                for (at, arm) in arms.iter().enumerate().rev() {
                    for doc in arm.trail.iter().rev() {
                        stack.push((indent, mode, doc));
                    }
                    // A body's lines indent from the pattern, past the
                    // arm's `| ` (06 §15.15 "`match`").
                    for doc in arm.body.iter().rev() {
                        stack.push((indent + ARM_LEAD, mode, doc));
                    }
                    for doc in arm.pattern.iter().rev() {
                        stack.push((indent, mode, doc));
                    }
                    for doc in arm.lead.iter().rev() {
                        stack.push((indent, Mode::Break, doc));
                    }
                    if at > 0 {
                        stack.push((indent, Mode::Break, &HARD));
                    }
                }
            }
        }
    }
    printer.finish()
}

struct Printer {
    out: String,
    col: usize,
    /// Nothing but indentation is on the current line.
    line_empty: bool,
}

impl Printer {
    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.out.push_str(text);
        match text.rfind('\n') {
            Some(at) => self.col = text[at + 1..].chars().count(),
            None => self.col += text.chars().count(),
        }
        self.line_empty = false;
    }

    fn trim_line_end(&mut self) {
        let kept = self.out.trim_end_matches(' ').len();
        self.out.truncate(kept);
    }

    fn reindent(&mut self, indent: usize) {
        self.trim_line_end();
        self.out.extend(std::iter::repeat_n(' ', indent));
        self.col = indent;
    }

    /// A line break, unless the line is still empty: then only its
    /// indentation changes.
    fn hard(&mut self, indent: usize) {
        if self.line_empty {
            self.reindent(indent);
        } else {
            self.newline(indent);
        }
    }

    fn newline(&mut self, indent: usize) {
        self.trim_line_end();
        self.out.push('\n');
        self.reindent(indent);
        self.line_empty = true;
    }

    /// Whether `docs`, flat, and what follows them up to the next line
    /// break fit in what is left of the line.
    fn fits(&self, docs: &[Doc], rest: &[(usize, Mode, &Doc)]) -> bool {
        self.fits_at(self.col, docs, rest)
    }

    /// Whether `docs` and what follows them fit, started at column `col`.
    fn fits_at(&self, col: usize, docs: &[Doc], rest: &[(usize, Mode, &Doc)]) -> bool {
        let mut left = WIDTH as isize - col as isize;
        let mut local: Vec<(Mode, &Doc)> = docs.iter().rev().map(|doc| (Mode::Flat, doc)).collect();
        let mut next_rest = rest.len();
        loop {
            if left < 0 {
                return false;
            }
            let (mode, doc) = match local.pop() {
                Some(item) => item,
                None => {
                    if next_rest == 0 {
                        return true;
                    }
                    next_rest -= 1;
                    let (_, mode, doc) = rest[next_rest];
                    (mode, doc)
                }
            };
            match doc {
                Doc::Text(text) => {
                    if let Some(at) = text.find('\n') {
                        return left >= text[..at].chars().count() as isize;
                    }
                    left -= text.chars().count() as isize;
                }
                Doc::Trail(_) => {}
                Doc::Line => match mode {
                    Mode::Flat => left -= 1,
                    Mode::Break => return true,
                },
                Doc::Soft => {
                    if mode == Mode::Break {
                        return true;
                    }
                }
                Doc::Hard | Doc::Blank | Doc::Arms(..) => return true,
                Doc::IfBreak(broken, flat) => {
                    local.push((mode, if mode == Mode::Break { broken } else { flat }));
                }
                Doc::Indent(docs, _) => {
                    for doc in docs.iter().rev() {
                        local.push((mode, doc));
                    }
                }
                Doc::Group(docs, _, hard) => {
                    let mode = if *hard { Mode::Break } else { mode };
                    for doc in docs.iter().rev() {
                        local.push((mode, doc));
                    }
                }
            }
        }
    }

    fn finish(mut self) -> String {
        self.trim_line_end();
        self.out
    }
}
