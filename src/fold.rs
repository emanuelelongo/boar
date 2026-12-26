//! Section folding and the display projection it needs.
//!
//! Bear folds headings (H1-H6) and multi-level lists, including todos:
//! the fold commands live in the heading menu (`EditorMenus.nib`
//! `headersMenu`, fold items added at runtime through the
//! `headersMenuCopy` outlet) and in the Side Actions chevrons at the
//! left margin (`MDSideActionsView foldButtonClicked:`,
//! `copyCodeButtonClicked:`). The folded lines disappear entirely, so
//! the editor shows a *projection* of the note while folds are active
//! and every edit made through the projection is spliced back into the
//! full text by a character diff — with no folds the projection is the
//! identity and the editor binds the note's own text.

use std::collections::BTreeSet;

use crate::markdown;

/// What a line is, for folding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Heading { level: usize },
    ListItem { level: usize },
    /// First line of a fenced code block (``` or ~~~).
    CodeFence,
    Other,
}

/// The heading rule matches the live editor's: `#`…`######` then a space.
pub fn heading_level(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    for n in 1..=6 {
        if trimmed.starts_with(&format!("{} ", "#".repeat(n))) {
            return Some(n);
        }
    }
    None
}

/// Bullet, numbered and task items, with the nesting level the editor
/// uses (half the leading spaces).
pub fn list_item_level(line: &str) -> Option<usize> {
    let leading = line.len() - line.trim_start().len();
    let trimmed = &line[leading..];
    let level = leading / 2;
    if markdown::parse_task(trimmed).is_some() {
        return Some(level);
    }
    let head: String = trimmed.chars().take(2).collect();
    if head == "- " || head == "* " || head == "+ " {
        return Some(level);
    }
    if markdown::parse_numbered(trimmed).is_some() {
        return Some(level);
    }
    None
}

pub fn is_code_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

pub fn line_kind(line: &str) -> LineKind {
    if let Some(level) = heading_level(line) {
        return LineKind::Heading { level };
    }
    if is_code_fence(line) {
        return LineKind::CodeFence;
    }
    if let Some(level) = list_item_level(line) {
        return LineKind::ListItem { level };
    }
    LineKind::Other
}

/// One foldable section: `anchor` is the heading or parent list item,
/// and `span` is the half-open range of full lines below it that fold.
#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub anchor: usize,
    pub start: usize,
    pub end: usize,
}

/// Every foldable section of a text, by full line index. A heading
/// folds until the next heading of the same or shallower level — its
/// sub-headings fold with it, as in the original; a list item folds
/// its deeper items (a plain paragraph closes it, a blank line does
/// not). The phantom empty line of a trailing newline never folds.
pub fn sections(lines: &[&str]) -> Vec<Section> {
    let mut out = Vec::new();
    let cap = if lines.len() > 1 && lines.last() == Some(&"") {
        lines.len() - 1
    } else {
        lines.len()
    };
    let code_lines = markdown::code_line_mask(&lines.join("\n"));
    let kinds: Vec<LineKind> = lines.iter().enumerate()
        .map(|(i,l)| if code_lines[i] { LineKind::Other }
            else { line_kind(l) }).collect();
    for (i, kind) in kinds.iter().enumerate() {
        let level = match kind {
            LineKind::Heading { level } => *level,
            LineKind::ListItem { level } => *level,
            _ => continue,
        };
        let is_heading = matches!(kind, LineKind::Heading { .. });
        let mut end = cap;
        for j in i + 1..cap {
            match &kinds[j] {
                LineKind::Heading { level: l2 } => {
                    if is_heading {
                        if *l2 <= level {
                            end = j;
                            break;
                        }
                    } else {
                        end = j;
                        break;
                    }
                }
                LineKind::ListItem { level: l2 } => {
                    if !is_heading && *l2 <= level {
                        end = j;
                        break;
                    }
                }
                _ => {
                    if !is_heading && !lines[j].trim().is_empty() {
                        end = j;
                        break;
                    }
                }
            }
        }
        if end > i + 1 {
            out.push(Section {
                anchor: i,
                start: i + 1,
                end,
            });
        }
    }
    out
}

/// The full lines hidden by the active fold anchors.
fn hidden_lines(lines: &[&str], anchors: &BTreeSet<usize>) -> BTreeSet<usize> {
    let mut hidden = BTreeSet::new();
    for sec in sections(lines) {
        if anchors.contains(&sec.anchor) {
            for l in sec.start..sec.end {
                hidden.insert(l);
            }
        }
    }
    hidden
}

/// A projection of the full text with folded sections removed, plus
/// the per-line maps back into the full text. All indices are in
/// characters (not bytes).
#[derive(Clone, Debug)]
pub struct Projection {
    pub text: String,
    /// Projection line -> full line.
    pub full_line: Vec<usize>,
    /// Projection line -> char index of its start in `text`.
    pub line_start: Vec<usize>,
    /// Char length of the full text.
    pub full_len: usize,
    /// Char index of each full line's start in the full text.
    pub full_line_start: Vec<usize>,
    pub full_lines: usize,
}

/// Identity projection: the text unchanged, with its line maps.
pub fn identity(full: &str) -> Projection {
    project(full, &BTreeSet::new())
}

pub fn project(full: &str, anchors: &BTreeSet<usize>) -> Projection {
    let lines: Vec<&str> = full.split('\n').collect();
    let hidden = hidden_lines(&lines, anchors);

    let mut full_line_start = Vec::with_capacity(lines.len());
    let mut full_len = 0usize;
    for line in &lines {
        full_line_start.push(full_len);
        full_len += line.chars().count() + 1;
    }

    let mut text = String::with_capacity(full.len());
    let mut full_line = Vec::with_capacity(lines.len());
    let mut line_start = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        if hidden.contains(&i) {
            continue;
        }
        if !text.is_empty() || i == 0 {
            if !text.is_empty() {
                text.push('\n');
            }
        }
        full_line.push(i);
        line_start.push(text.chars().count());
        text.push_str(line);
    }

    Projection {
        text,
        full_line,
        line_start,
        full_len,
        full_line_start,
        full_lines: lines.len(),
    }
}

impl Projection {
    pub fn is_identity(&self) -> bool {
        self.full_line.len() == self.full_lines
    }

    /// Map a char index of the projection to the same char in the full
    /// text (a line's newline maps to that full line's newline).
    pub fn full_char(&self, proj_char: usize) -> usize {
        if self.is_identity() {
            return proj_char.min(self.full_len);
        }
        for i in 0..self.full_line.len() {
            let start = self.line_start[i];
            let next = self
                .line_start
                .get(i + 1)
                .copied()
                .unwrap_or(self.text.chars().count() + 1);
            if proj_char < next || (i + 1 == self.full_line.len() && proj_char <= next) {
                return (self.full_line_start[self.full_line[i]] + (proj_char - start))
                    .min(self.full_len);
            }
        }
        self.full_len
    }

    /// The projection line that shows a given full line, if visible.
    pub fn proj_line_of_full(&self, full: usize) -> Option<usize> {
        self.full_line.iter().position(|&f| f == full)
    }
}

fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(text.len())
}

/// Splice an edit made through the projection back into the full text,
/// shifting the fold anchors past the edit and re-anchoring any that
/// survive on a line that is no longer foldable. `caret` is the edit's
/// char position after the change (the primary cursor in bound text):
/// a pure insertion is placed at the caret, which tells a newline typed
/// at a line end from one typed at the position the diff would pick.
/// Returns false when nothing changed.
#[allow(clippy::too_many_arguments)]
pub fn apply_edit(
    full: &mut String,
    before: &str,
    after: &str,
    proj: &Projection,
    anchors: &mut BTreeSet<usize>,
    caret: Option<usize>,
) -> bool {
    if before == after {
        return false;
    }

    let b_chars: Vec<char> = before.chars().collect();
    let a_chars: Vec<char> = after.chars().collect();
    let mut p = 0usize;
    let min_len = b_chars.len().min(a_chars.len());
    while p < min_len && b_chars[p] == a_chars[p] {
        p += 1;
    }
    let mut s = 0usize;
    while s < min_len - p && b_chars[b_chars.len() - 1 - s] == a_chars[a_chars.len() - 1 - s] {
        s += 1;
    }

    let region: String = a_chars[p..a_chars.len() - s].iter().collect();
    let removed: String = b_chars[p..b_chars.len() - s].iter().collect();

    let full_start = if removed.is_empty() && !region.is_empty() {
        match caret {
            Some(c) => proj
                .full_char(c.saturating_sub(region.chars().count()))
                .min(proj.full_char(p)),
            None => proj.full_char(p),
        }
    } else {
        proj.full_char(p)
    };
    // When no suffix was common the region runs to the end of the
    // text; a pure insertion removes nothing, so it ends where it
    // starts.
    let full_end = if removed.is_empty() {
        full_start
    } else {
        proj.full_char(b_chars.len() - s)
    };

    let delta = region.matches('\n').count() as i64 - removed.matches('\n').count() as i64;

    let full_byte_start = char_to_byte(full, full_start);
    let full_byte_end = char_to_byte(full, full_end);
    let mut new_full = String::with_capacity(full.len() + region.len());
    new_full.push_str(&full[..full_byte_start]);
    new_full.push_str(&region);
    new_full.push_str(&full[full_byte_end..]);
    *full = new_full;

    // The last full line touched by the replaced region: lines past it
    // move by the line delta, the rest keep their positions.
    let line_of = |c: usize| -> usize {
        let mut line = 0;
        for (i, &st) in proj.full_line_start.iter().enumerate() {
            if st <= c {
                line = i;
            } else {
                break;
            }
        }
        line
    };
    let le = if full_end == 0 {
        0
    } else {
        line_of(full_end - 1)
    };

    let mut shifted: BTreeSet<usize> = BTreeSet::new();
    for &a in anchors.iter() {
        let v = if a > le {
            (a as i64 + delta).max(0) as usize
        } else {
            a
        };
        shifted.insert(v);
    }
    // Keep only anchors that still sit on a foldable line.
    let lines: Vec<&str> = full.split('\n').collect();
    let valid: BTreeSet<usize> = sections(&lines)
        .into_iter()
        .map(|sec| sec.anchor)
        .collect();
    *anchors = shifted.intersection(&valid).copied().collect();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[usize]) -> BTreeSet<usize> {
        items.iter().copied().collect()
    }

    #[test]
    fn sections_follow_heading_levels() {
        let text = "# A\ntext\n## B\nx\n# C\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let secs = sections(&lines);
        // H1 folds through the H2 subsection until the next H1.
        assert!(secs.iter().any(|s| s.anchor == 0 && s.start == 1 && s.end == 4));
        assert!(secs.iter().any(|s| s.anchor == 2 && s.start == 3 && s.end == 4));
        assert!(!secs.iter().any(|s| s.anchor == 4));
    }

    #[test]
    fn sections_fold_lists() {
        let text = "- a\n  - b\n    - c\n- d\npara";
        let lines: Vec<&str> = text.split('\n').collect();
        let secs = sections(&lines);
        assert!(secs.iter().any(|s| s.anchor == 0 && s.start == 1 && s.end == 3));
        assert!(secs.iter().any(|s| s.anchor == 1 && s.start == 2 && s.end == 3));
        assert!(!secs.iter().any(|s| s.anchor == 3));
    }

    #[test]
    fn list_section_closes_at_paragraph() {
        let text = "- a\n  - b\n\npara\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let secs = sections(&lines);
        // The blank line stays inside the section; "para" closes it.
        assert!(secs.iter().any(|s| s.anchor == 0 && s.start == 1 && s.end == 3));
    }

    #[test]
    fn project_removes_only_the_span() {
        let text = "# H\ntext under\n## Sub\ntext\n# H2\nafter\n";
        let anchors = set(&[0]);
        let proj = project(text, &anchors);
        // The H1's section includes the H2; the next H1 shows again.
        assert_eq!(proj.text, "# H\n# H2\nafter\n");
        assert_eq!(proj.full_line, vec![0, 4, 5, 6]);
        assert_eq!(proj.full_char(0), 0);
        // "# H\n" is 4 chars; the next visible line "# H2" starts at
        // proj char 4, which is full char 27 (after the hidden lines).
        assert_eq!(proj.full_char(4), 27);
    }

    #[test]
    fn project_keeps_source_newlines_faithful() {
        let no_trailing = "# H\nunder";
        let proj = project(no_trailing, &set(&[0]));
        assert_eq!(proj.text, "# H");
        let with_trailing = "# H\nunder\n";
        let proj = project(with_trailing, &set(&[0]));
        assert_eq!(proj.text, "# H\n");
        let plain = identity("a\nb");
        assert_eq!(plain.text, "a\nb");
    }

    #[test]
    fn identity_projection_matches() {
        let text = "a\nb\n";
        let proj = identity(text);
        assert!(proj.is_identity());
        assert_eq!(proj.text, text);
        assert_eq!(proj.full_char(3), 3);
    }

    #[test]
    fn splice_typing_mid_line() {
        let full = "# H\ntext under\n## Sub\ntext\n# H2\nafter\n".to_string();
        let anchors = set(&[0]);
        let proj = project(&full, &anchors);
        let before = proj.text.clone(); // "# H\n# H2\nafter\n"
        let after = before.replace("# H2", "# H2x");
        let mut f = full.clone();
        let mut a = anchors.clone();
        assert!(apply_edit(&mut f, &before, &after, &proj, &mut a, None));
        assert_eq!(f, "# H\ntext under\n## Sub\ntext\n# H2x\nafter\n");
        assert_eq!(a, set(&[0]));
    }

    #[test]
    fn splice_delete_line_above_keeps_anchor_shifted() {
        let full = "a\n# H\nunder\n".to_string();
        let anchors = set(&[1]);
        let proj = project(&full, &anchors);
        let before = proj.text.clone();
        let after = before.replacen("a\n", "", 1);
        let mut f = full.clone();
        let mut a = anchors.clone();
        assert!(apply_edit(&mut f, &before, &after, &proj, &mut a, None));
        assert_eq!(f, "# H\nunder\n");
        assert_eq!(a, set(&[0]));
    }

    #[test]
    fn splice_deleting_the_anchor_drops_the_fold_but_keeps_content() {
        let full = "# H\nunder\n tail\n".to_string();
        let anchors = set(&[0]);
        let proj = project(&full, &anchors);
        let before = proj.text.clone(); // "# H\n"
        let after = String::from(" tail\n");
        let mut f = full.clone();
        let mut a = anchors.clone();
        assert!(apply_edit(&mut f, &before, &after, &proj, &mut a, None));
        // The hidden section content survives the anchor's deletion,
        // as folding does in the original.
        assert_eq!(f, " tail\nunder\n tail\n");
        assert!(a.is_empty());
    }

    #[test]
    fn splice_across_a_fold_takes_the_hidden_lines_with_it() {
        // Selecting across a folded region deletes the hidden content
        // between, exactly as a selection in the original would.
        let full = "# A\nhidden1\nhidden2\n# B\n".to_string();
        let anchors = set(&[0]);
        let proj = project(&full, &anchors);
        let before = proj.text.clone();
        let after = String::from("\n");
        let mut f = full.clone();
        let mut a = anchors.clone();
        assert!(apply_edit(&mut f, &before, &after, &proj, &mut a, None));
        assert_eq!(f, "\n");
        assert!(a.is_empty());
    }

    #[test]
    fn splice_newline_typing_keeps_all_anchors() {
        let full = "# A\nunder\npara\n".to_string();
        let anchors = set(&[0]);
        let proj = project(&full, &anchors);
        let before = proj.text.clone(); // "# A\n"
        // The user presses Enter at the end of the visible heading;
        // the caret ends up after the inserted newline.
        let after = String::from("# A\n\n");
        let mut f = full.clone();
        let mut a = anchors.clone();
        assert!(apply_edit(&mut f, &before, &after, &proj, &mut a, Some(4)));
        assert_eq!(f, "# A\n\nunder\npara\n");
        assert_eq!(a, set(&[0]));
    }

    #[test]
    fn anchors_revalidate_after_level_change() {
        let full = "# A\nunder\n".to_string();
        let anchors = set(&[0]);
        let proj = project(&full, &anchors);
        let before = proj.text.clone();
        let after = String::from("A\n");
        let mut f = full.clone();
        let mut a = anchors.clone();
        assert!(apply_edit(&mut f, &before, &after, &proj, &mut a, None));
        assert_eq!(f, "A\nunder\n");
        assert!(a.is_empty());
    }

    #[test]
    fn level_change_of_a_folded_heading_keeps_its_fold() {
        let full = "# A\nunder\npara\n".to_string();
        let anchors = set(&[0]);
        let proj = project(&full, &anchors);
        let before = proj.text.clone(); // "# A\n"
        let after = before.replacen("# A", "### A", 1);
        let mut f = full.clone();
        let mut a = anchors.clone();
        assert!(apply_edit(&mut f, &before, &after, &proj, &mut a, None));
        assert_eq!(f, "### A\nunder\npara\n");
        // The anchor line is still a heading, now level 3.
        assert_eq!(a, set(&[0]));
    }

    #[test]
    fn hidden_lines_of_nested_folds_union() {
        let text = "# A\none\n## B\ntwo\n# C\nthree\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let hidden = hidden_lines(&lines, &set(&[0, 2]));
        assert!(hidden.contains(&1) && hidden.contains(&3));
        assert!(!hidden.contains(&4));
    }
}
