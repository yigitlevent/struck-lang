#!/usr/bin/env python3
"""An mdBook preprocessor for the changelog pages (docs/book.toml runs it).

release-please writes each version heading as a link:
    ## [0.3.0](https://github.com/.../compare/struck-v0.2.0...struck-v0.3.0) (2026-12-12)
mdBook wraps every heading in its own link, so the sidebar outline shows a
linked heading blank. This keeps the heading as text and puts the link on
the line below it, and drops the empty `## Changelog` each file ends with.
The CHANGELOG files stay as release-please writes them.
"""

import json
import re
import sys

COMPARE = re.compile(
    r"^## \[([^\]]+)\]\(([^)]*-v([0-9][^)]*)\.\.\.[^)]*)\)(.*)$", re.MULTILINE
)
LINKED = re.compile(r"^## \[([^\]]+)\]\(([^)]*)\)(.*)$", re.MULTILINE)
EMPTY = re.compile(r"^## Changelog[ \t]*\n?", re.MULTILINE)


def rewrite(text):
    text = COMPARE.sub(r"## \1\4\n\n[All changes since \3](\2)", text)
    text = LINKED.sub(r"## \1\3\n\n[Release notes](\2)", text)
    return EMPTY.sub("", text)


def walk(node):
    if isinstance(node, list):
        for item in node:
            walk(item)
    elif isinstance(node, dict):
        chapter = node.get("Chapter")
        if isinstance(chapter, dict):
            path = (chapter.get("path") or "").replace("\\", "/")
            if path.startswith("changelog/"):
                chapter["content"] = rewrite(chapter["content"])
        for value in node.values():
            walk(value)


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "supports":
        sys.exit(0)
    _context, book = json.load(sys.stdin)
    walk(book)
    json.dump(book, sys.stdout)


if __name__ == "__main__":
    main()
