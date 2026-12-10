// Colours `struck`, `struck-types` and `struck-tests` blocks in the Markdown
// preview. The preview colours code with highlight.js, which has no Struck
// and never reads TextMate grammars, so this markdown-it plugin colours
// those blocks itself, with highlight.js's classes, which the preview's
// theme styles. Keywords, literals, primitive types and numbers come from
// the TextMate grammar, so the editor and the preview agree.
import * as fs from "fs";
import * as path from "path";

interface Rule {
  match?: string;
  name?: string;
  patterns?: Rule[];
}

interface Grammar {
  repository: Record<string, Rule>;
}

// highlight.js's class for each grammar scope this plugin colours.
const CLASSES: [RegExp, string][] = [
  [/^keyword|^storage/, "hljs-keyword"],
  [/^constant\.language|^variable\.language/, "hljs-literal"],
  [/^entity\.name\.type\.primitive/, "hljs-type"],
  [/^constant\.numeric/, "hljs-number"],
  [/^support\.function/, "hljs-built_in"],
];

const LANGUAGES = /^struck(?:-types|-tests)?$/i;

type Highlight = (code: string, language: string, attributes: string) => string;

interface MarkdownIt {
  options: { highlight?: Highlight | null };
}

export function extendMarkdownIt(md: MarkdownIt): MarkdownIt {
  const tokens = tokenizer();
  const fallback = md.options.highlight;
  md.options.highlight = (code, language, attributes) => {
    if (tokens !== undefined && LANGUAGES.test(language.trim().split(/\s+/)[0] ?? "")) {
      return `<div>${colour(code, tokens)}</div>`;
    }
    return fallback ? fallback(code, language, attributes) : "";
  };
  return md;
}

interface Tokens {
  pattern: RegExp;
  // The class of each capture group, in order.
  classes: string[];
}

// One regex of every token, a capture group each, first match wins: the
// fixed forms first (comments, strings, characters, attributes), then the
// grammar's words and numbers, then type names and called functions.
function tokenizer(): Tokens | undefined {
  let grammar: Grammar;
  try {
    grammar = JSON.parse(
      fs.readFileSync(path.join(__dirname, "..", "syntaxes", "struck.tmLanguage.json"), "utf8"),
    ) as Grammar;
  } catch {
    return undefined;
  }
  const parts: [string, string][] = [
    ["//.*", "hljs-comment"],
    ["/\\*[\\s\\S]*?\\*/", "hljs-comment"],
    ['"(?:\\\\.|[^"\\\\])*"', "hljs-string"],
    ["'(?:\\\\(?:u\\{[0-9A-Fa-f]{1,6}\\}|.)|[^'\\\\])'", "hljs-string"],
    ["@[a-z_][A-Za-z0-9_]*", "hljs-meta"],
  ];
  const visit = (rule: Rule): void => {
    const found = CLASSES.find(([scope]) => scope.test(rule.name ?? ""));
    if (rule.match !== undefined && found !== undefined) {
      parts.push([rule.match, found[1]]);
    }
    rule.patterns?.forEach(visit);
  };
  for (const name of ["keywords", "constants", "builtin-types", "numbers", "assert"]) {
    const rule = grammar.repository[name];
    if (rule !== undefined) {
      visit(rule);
    }
  }
  parts.push(["\\b[A-Z][A-Za-z0-9]*\\b", "hljs-title class_"]);
  parts.push(["\\b[a-z][A-Za-z0-9_]*(?=\\s*\\()", "hljs-title function_"]);
  // Groups inside a grammar regex don't count: make them non-capturing.
  const plain = (source: string): string => source.replace(/\((?!\?)/g, (open, at: number) =>
    source[at - 1] === "\\" ? open : "(?:");
  try {
    return {
      pattern: new RegExp(parts.map(([source]) => `(${plain(source)})`).join("|"), "g"),
      classes: parts.map(([, name]) => name),
    };
  } catch {
    return undefined;
  }
}

function colour(code: string, tokens: Tokens): string {
  let html = "";
  let last = 0;
  for (const found of code.matchAll(tokens.pattern)) {
    const at = found.index ?? 0;
    if (found[0] === "") {
      continue;
    }
    const group = found.findIndex((text, index) => index > 0 && text !== undefined);
    html += escape(code.slice(last, at));
    html += `<span class="${tokens.classes[group - 1]}">${escape(found[0])}</span>`;
    last = at + found[0].length;
  }
  return html + escape(code.slice(last));
}

function escape(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}
