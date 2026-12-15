// Struck highlighting for the docs site: registers `struck`, `struck-types`,
// `struck-tests` and `struck-sketch` (an illustration no check runs) with
// mdBook's highlight.js, then highlights those blocks, which mdBook left
// plain because it ran before this file loaded. mdBook names a block by the
// first word of its info string, so `struck id=shapes uses=base` is `struck`.
// The groups follow the VS Code grammar
// (editors/vscode/syntaxes/struck.tmLanguage.json) so that struck.css can
// give each the color VS Code gives its scope. Together they are the lexer's
// keywords (06 §15.16); tests/all/docs.rs checks it.
(function () {
  var hljs = window.hljs;
  if (!hljs) return;

  var KEYWORDS = {
    // keyword.control, keyword.control.import
    keyword: "if else match while for in is return try parallel when import export as from",
    // storage.type, storage.modifier
    storage: "type nominal schema trait impl table let const extern test " +
      "mut ref rec move copy dyn pub unsafe where",
    // variable.language
    self: "this Self",
  };
  var LITERALS = "true false";
  var PRIMITIVES =
    "i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 bool char str unit never";

  // An identifier that is no keyword, literal or primitive.
  var reserved = [KEYWORDS.keyword, KEYWORDS.storage, KEYWORDS.self, LITERALS, PRIMITIVES]
    .join(" ")
    .split(" ");
  var notReserved = "(?!(?:" + reserved.join("|") + ")\\b)";
  var lower = "\\b" + notReserved + "[a-z_][A-Za-z0-9_]*\\b";

  function struck(hljs) {
    return {
      name: "Struck",
      aliases: ["struck-types", "struck-tests", "struck-sketch"],
      keywords: {
        keyword: KEYWORDS.keyword,
        storage: KEYWORDS.storage,
        self: KEYWORDS.self,
        literal: LITERALS,
        built_in: PRIMITIVES,
      },
      contains: [
        hljs.C_LINE_COMMENT_MODE,
        hljs.C_BLOCK_COMMENT_MODE,
        hljs.QUOTE_STRING_MODE,
        hljs.APOS_STRING_MODE,
        {
          className: "number",
          begin: /\b(0x[0-9A-Fa-f_]+|0o[0-7_]+|0b[01_]+|[0-9][0-9_]*(\.[0-9][0-9_]*)?([eE][+-]?[0-9_]+)?)([iu](8|16|32|64|128|size)|f32|f64)?\b/,
          relevance: 0,
        },
        { className: "meta", begin: /@[a-z_][A-Za-z0-9_]*/ },
        { className: "storage", begin: /=>|->/, relevance: 0 },
        { className: "operator", begin: /\|>|\.\.\.?|==|!=|<=|>=|&&|\|\||[+\-*\/%=<>&|?:!]/, relevance: 0 },
        { className: "enum", begin: /(?<=\.)[A-Z][A-Za-z0-9]*\b/, relevance: 0 },
        { className: "title", begin: new RegExp(lower + "(?=\\s*(<[^>]*>)?\\()"), relevance: 0 },
        { className: "type", begin: /\b(?!Self\b)[A-Z][A-Za-z0-9]*\b/, relevance: 0 },
        { className: "variable", begin: new RegExp(lower), relevance: 0 },
      ],
    };
  }

  hljs.registerLanguage("struck", struck);

  var highlight = hljs.highlightElement || hljs.highlightBlock;
  document
    .querySelectorAll(
      "code.language-struck, code.language-struck-types, code.language-struck-tests, " +
        "code.language-struck-sketch"
    )
    .forEach(function (block) {
      delete block.dataset.highlighted;
      block.textContent = block.textContent;
      highlight.call(hljs, block);
      block.classList.add("hljs");
    });
})();
