# Welcome to Boar Note for iOS

Try editing the examples in this guide for iPhone and iPad. For a fresh copy, open **Settings → Workspaces → Restore Welcome Note**.

![Boar Note illustration](assets/boarnote-welcome.png)

#start-here

## Write and navigate

Tap the note to place the cursor and start writing. Use the toolbar above the keyboard to format text. Customize it under **Settings → Editor**.

- Use the compose button to start a note and the magnifying glass to search your library. In a note, use **Find in note** from the **Note options** menu.
- Type a tag such as #projects/boarnote to organize the note. Tap its parent in the sidebar to see notes filed under nested tags.
- Use **Note options** to pin, archive or move a note to Trash. Open the sidebar to switch workspaces and browse their tags.
- In **Settings → Appearance**, choose a theme or change the document text size.

## Format text

Try **bold**, *italic*, ~underline~, ~~strikethrough~~, ==highlight== and `inline code`.

Use [links to websites](https://www.markdownguide.org/) and wiki links with a custom label, like [[Welcome to Boar Note for iOS|this guide]]. Tap a link to follow it. To insert a photo, open **+** above the keyboard and choose **Add image**. The Markdown for an image looks like `![Description](assets/photo.png)`. Emoji work too 🐗

> A quote is useful when you want to set a passage apart.

To paste a copied image, touch and hold where you want it, then choose **Paste**.

---

## Lists and tasks

- A bullet
  - A nested bullet
- Use the keyboard toolbar to start a list or checklist.

1. An ordered step
2. Another step

- [x] Open the guide.
- [ ] Tap this checkbox to complete the task.

## Editable tables

| Feature | How to try it | Ready |
| :--- | :---: | ---: |
| Edit a cell | Tap it and type | Yes |
| Navigate | Tap the next cell | Yes |
| Insert a row or column | Tap a cell, then open **Table options** | Yes |

The grid menu works on the highlighted row and column. It can also move, delete or align cells by row or column and copy the table as Markdown or tab-separated values. **Show Markdown** opens the source. **Show Table** brings back the grid.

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

Use three backticks to start and end a code block. You can put the language name after the opening backticks.

```rust
fn main() {
    println!("Hello from Boar Note!");
}
```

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

A footnote adds detail without interrupting the sentence.[^1] Tap either label to jump between the reference and its definition.

## Protect, move and share notes

- Use **Lock note…** in **Note options** to protect a note with a password.
- Use the Share button to send a copy of the current note. Touch and hold the gear in the sidebar. **Backup all notes** exports a ZIP with attachments, and **Import notes or backup** opens it.
- Select a workspace in the sidebar to switch libraries. Its tags appear beneath it. Manage them in **Settings → Workspaces**.
- Open **Settings → Workspace Sync** to connect the current workspace to iCloud, Dropbox, or an S3-compatible bucket. Pull down at the top of the notes list or use **Sync now**.

[^1]: This is the footnote definition. Its label matches the reference in the text.
