# Boar Note Markdown syntax

Use this syntax when composing Markdown notes for `boar update ID`. Run
`boar list` to check the note format and `boar read ID` to inspect its exact
source. Preserve the format reported by `list`. When changing a section, use
`--start-line N --line-count N` to replace only those existing lines.

## Text and structure

- Separate paragraphs with a blank line. Use a space after the heading marker,
  from `# Title` to `###### Heading`.
- Use `**bold**` or `__bold__`, `*italic*` or `_italic_`, `~underline~`,
  `~~strikethrough~~`, and `==highlight==` or `::highlight::`.
- For colored highlights, use `=={blue}text==`. The available colors are
  `green`, `red`, `blue`, `yellow`, and `purple`.
- Wrap inline code in backticks. Escape a literal Markdown marker with a
  backslash, as in `\*asterisk`.
- Use `> Quoted text` for a block quote and `---` on its own line for a
  horizontal rule.
- Use `- Item` for bullets, `1. Item` for numbered lists, `- [ ] Task` for
  open tasks, and `- [x] Task` for completed tasks. Indent nested items with
  two spaces per level.

```markdown
An inline `command` in a sentence.

- Parent item
  - Nested item
- [ ] Follow up
```

## Links, tags, and attachments

- Use `[Label](https://example.com)` for a web link and
  `[Jump](#project-notes)` to link to `## Project notes` in the same note.
- Use `[[Note title]]` or `[[Note title|Custom label]]` for a wiki link to a
  note. For an ID-based link, reuse a `boar://` URL copied from the app.
- Use `[Label][ref]` in prose and `[ref]: https://example.com` on its own
  line to define the destination.
- Use `#projects/boarnote` for a nested tag. A heading has a space after its
  `#` marker.
- Put `![Description](assets/photo.png)` on its own line to display an
  existing image. Preserve the actual path from the note. Use
  `boar assets add NOTE_ID IMAGE_FILE` to import a new image and append its
  Markdown reference.

## Tables, callouts, and footnotes

Use a header row followed by an alignment row. Use `:---` for left,
`:---:` for center, and `---:` for right. Outer pipes are optional. Escape
a pipe inside a cell as `\|`.

```markdown
| Name | Status | Count |
| :--- | :----: | ----: |
| Draft | Ready | 3 |
```

A callout starts with a quoted type marker and an optional title. The
supported types are `NOTE`, `TIP`, `IMPORTANT`, `WARNING`, and `CAUTION`.
Use matching labels for footnote references and definitions.

```markdown
> [!TIP] Optional title
> Continue the callout on quoted lines.

This sentence has a footnote.[^detail]

[^detail]: Footnote text goes here.
```

## Code, math, and diagrams

Put fences on their own lines. Use at least three backticks or tildes, and
close with the same character and at least the same length. An optional
language name enables syntax highlighting for recognized languages.

````markdown
```rust
let ready = true;
```

Inline math uses $E=mc^2$.

$$
\frac{1}{2}
$$

```mermaid
flowchart LR
    Draft --> Review
```
````

Use single dollar signs with no spaces just inside them for inline math.
Use standalone `$$` lines or a fence labeled `math` for display math.
Mermaid blocks use a fence labeled `mermaid` and start with a diagram
declaration, such as `flowchart LR`.
