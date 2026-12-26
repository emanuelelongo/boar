# Welcome to Boar Note

This note is a hands-on guide to Boar Note on desktop. Try editing the examples, or choose **Help → Restore Welcome Note** for a fresh copy.

![Boar Note illustration](assets/boarnote-welcome.png)

#start-here

## Write and navigate

- Press **Cmd/Ctrl+N** to create a note. **Quick Open** jumps to a note by title. **Find** searches the current note and can replace matches.
- Type a tag such as #projects/boarnote to file this note. Select its parent in the sidebar to see notes filed under nested tags.
- Pin useful notes, archive finished work, and use **Trash** to restore or permanently delete notes. The sidebar also collects today's notes, tasks, untagged notes and locked notes.
- Switch to **Reading View** for a clean page. In the editor, click the heading control in the margin to fold a section, change its level or copy its Markdown heading link.
- Open **Preferences** for themes, typography, line spacing and page width. **Focus Mode** hides distractions, and **Typewriter Mode** gives the current text more room around it. The note info panel shows word and character counts.

## Format text

Try **bold**, *italic*, ~underline~, ~~strikethrough~~, ==highlight== and `inline code`.

Use [links to websites](https://www.markdownguide.org/) and wiki links with a custom label, like [[Welcome to Boar Note|this guide]]. Click a link to follow it. To edit its Markdown, place the caret nearby and move into the link with the arrow keys. To add images or other files, use **Add files…** in the note menu. The Markdown for an image looks like `![Description](assets/photo.png)`. Emoji work too 🐗

> A quote is useful when you want to set a passage apart.

To paste a copied image, place the cursor and press **Cmd/Ctrl+V**.

---

## Lists and tasks

- A bullet
  - A nested bullet
- Use Tab and Shift+Tab to change the nesting level.

1. An ordered step
2. Another step

- [x] Open the guide.
- [ ] Click this checkbox to complete the task.

## Editable tables

| Feature | How to try it | Ready |
| :--- | :---: | ---: |
| Edit a cell | Click it and type | Yes |
| Navigate | Tab or Shift+Tab | Yes |
| Insert a row or column | Select a cell, then use the grid menu | Yes |

The grid menu works on the highlighted row and column. It can also move, delete or align cells by row or column and copy the table as Markdown or tab-separated values. **Show Markdown** opens the source. **Show table** brings back the grid.

## Callouts

> [!NOTE]
> Add useful context.

> [!TIP] A title of your own
> Add optional title text after the marker. Style the body with **bold** or `code`.

> [!IMPORTANT]
> Draw attention to an essential detail.

> [!WARNING]
> Flag something that could go wrong.

> [!CAUTION]
> Highlight a risk.

## Code, math and diagrams

Name a language in a fenced block to enable syntax highlighting.

```rust
fn main() {
    println!("Hello from Boar Note!");
}
```

With the caret at the end of a code block, press **Cmd/Ctrl+Enter** to return to prose.

Write formulas inline, like $E=mc^2$, or use a display block.

$$
\int_0^1 x^2\,dx = \frac{1}{3}
$$

Mermaid diagrams render from fenced Markdown. Move the caret into the formula or diagram to edit its source.

```mermaid
flowchart LR
    Draft --> Review --> Publish
```

## Footnotes

A footnote adds detail without interrupting the sentence.[^1] Click either label to jump between the reference and its definition. Moving the keyboard cursor through a footnote reveals its Markdown for editing.

## Protect, move and share notes

- Set a note to **Read-only** to prevent accidental edits, or **Encrypt** it with a password to lock its contents.
- Use **File → Import Notes or Backup** or **Backup Notes** to move or back up your library.
- Use **Export** for Markdown, HTML, plain text, RTF, Word, EPUB, JPG, TextBundle or JSON. Use **Print / Save as PDF** for a PDF.
- Use the workspace selector beside the cloud to switch libraries. Manage them in **Settings → Workspaces**.
- Click the cloud to connect the current workspace to Dropbox or an S3-compatible bucket. Use **Sync now** or scroll past the top of the note list.

[^1]: This is the footnote definition. Its label matches the reference in the text.
