use std::ops::Range;

use eframe::egui::{self, Ui};

use crate::markdown::{self, TableAlignment};
use crate::model::Note;

#[derive(Clone, Copy, Debug)]
pub struct TableTarget {
    pub start: usize,
    pub row: usize,
    pub column: usize,
}

#[derive(Clone, Debug)]
pub struct TableEditor {
    pub start: usize,
    source: Range<usize>,
    original: String,
    modified: chrono::DateTime<chrono::Utc>,
    rows: Vec<Vec<String>>,
    alignment: Vec<TableAlignment>,
    pub row: usize,
    pub column: usize,
    pub focus_cell: bool,
    pub click_x: Option<f32>,
}

impl TableEditor {
    pub fn new(note: &Note, target: TableTarget) -> Option<Self> {
        let start = note.body.char_indices().nth(target.start)?.0;
        let lines: Vec<_> = note.body.get(start..)?.split('\n').collect();
        let (rows, alignment) = markdown::table_rows(&lines, 0)?;
        let last_line = rows.len();
        let end = start
            + lines[..last_line]
                .iter()
                .map(|line| line.len() + 1)
                .sum::<usize>()
            + lines[last_line].trim_end_matches('\r').len();
        let source = start..end;
        Some(Self {
            start: target.start,
            original: note.body[source.clone()].to_owned(),
            modified: note.modified,
            source,
            row: target.row.min(rows.len() - 1),
            column: target.column.min(alignment.len() - 1),
            rows,
            alignment,
            focus_cell: true,
            click_x: None,
        })
    }

    pub fn replacement(&self, note: &Note) -> Result<Option<String>, String> {
        if (note.encrypted && !note.unlocked) || note.read_only {
            return Err("This note is no longer editable.".into());
        }
        if !self.matches(note) {
            return Err("The table changed while it was being edited.".into());
        }
        let lines: Vec<_> = self.original.split('\n').collect();
        if markdown::table_rows(&lines, 0)
            .is_some_and(|(rows, alignment)| rows == self.rows && alignment == self.alignment)
        {
            return Ok(None);
        }
        let mut updated = note.body.clone();
        updated.replace_range(self.source.clone(), &self.markdown());
        Ok(Some(updated))
    }

    pub fn matches(&self, note: &Note) -> bool {
        note.modified == self.modified
            && note.body.get(self.source.clone()) == Some(self.original.as_str())
    }

    pub fn contains_caret(&self, byte: usize) -> bool {
        (self.source.start..=self.source.end).contains(&byte)
    }

    pub fn accept_edit(&mut self, note: &Note) {
        self.source.end = self.source.start + self.markdown().len();
        self.original = note.body[self.source.clone()].to_owned();
        self.modified = note.modified;
    }

    pub fn cell_mut(&mut self) -> &mut String {
        &mut self.rows[self.row][self.column]
    }

    pub fn move_focus(&mut self, backwards: bool) {
        let columns = self.alignment.len();
        let index = self.row * columns + self.column;
        let count = self.rows.len() * columns;
        let next = if backwards {
            (index + count - 1) % count
        } else {
            (index + 1) % count
        };
        self.row = next / columns;
        self.column = next % columns;
        self.focus_cell = true;
    }

    fn markdown(&self) -> String {
        let indent = &self.original
            [..self.original.len() - self.original.trim_start_matches([' ', '\t']).len()];
        let ending = if self.original.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let row_string = |cells: &[String]| format!("{indent}| {} |", cells.join(" | "));
        let mut lines = Vec::with_capacity(self.rows.len() + 1);
        for (index, row) in self.rows.iter().enumerate() {
            let cells: Vec<_> = row
                .iter()
                .map(|cell| cell.replace(['\n', '\r'], " ").replace('|', "\\|"))
                .collect();
            lines.push(row_string(&cells));
            if index == 0 {
                let separators: Vec<_> = self
                    .alignment
                    .iter()
                    .map(|alignment| match alignment {
                        TableAlignment::Left => "---".to_owned(),
                        TableAlignment::Center => ":---:".to_owned(),
                        TableAlignment::Right => "---:".to_owned(),
                    })
                    .collect();
                lines.push(row_string(&separators));
            }
        }
        lines.join(ending)
    }

    fn insert_row(&mut self, index: usize) {
        self.rows
            .insert(index, vec![String::new(); self.alignment.len()]);
        self.row = index;
        self.focus_cell = true;
    }

    fn insert_column(&mut self, index: usize) {
        for row in &mut self.rows {
            row.insert(index, String::new());
        }
        self.alignment.insert(index, TableAlignment::Left);
        self.column = index;
        self.focus_cell = true;
    }

    fn swap_columns(&mut self, index: usize) {
        for row in &mut self.rows {
            row.swap(self.column, index);
        }
        self.alignment.swap(self.column, index);
        self.column = index;
        self.focus_cell = true;
    }

    pub fn controls(&mut self, ui: &mut Ui, palette: &crate::theme::Palette) -> bool {
        let mut changed = false;
        ui.menu_button("Row", |ui| {
            crate::theme::menu_contents(ui, palette);
            if ui.button("Insert below").clicked() {
                self.insert_row(self.row + 1);
                changed = true;
                ui.close_menu();
            }
            if ui
                .add_enabled(self.row > 0, egui::Button::new("Insert above"))
                .clicked()
            {
                self.insert_row(self.row);
                changed = true;
                ui.close_menu();
            }
            ui.separator();
            if ui
                .add_enabled(self.row > 1, egui::Button::new("Move up"))
                .clicked()
            {
                self.rows.swap(self.row, self.row - 1);
                changed = true;
                self.row -= 1;
                self.focus_cell = true;
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    self.row > 0 && self.row + 1 < self.rows.len(),
                    egui::Button::new("Move down"),
                )
                .clicked()
            {
                self.rows.swap(self.row, self.row + 1);
                changed = true;
                self.row += 1;
                self.focus_cell = true;
                ui.close_menu();
            }
            if ui
                .add_enabled(self.row > 0, egui::Button::new("Delete row"))
                .clicked()
            {
                self.rows.remove(self.row);
                changed = true;
                self.row = self.row.min(self.rows.len() - 1);
                self.focus_cell = true;
                ui.close_menu();
            }
        });
        ui.menu_button("Column", |ui| {
            crate::theme::menu_contents(ui, palette);
            if ui.button("Insert left").clicked() {
                self.insert_column(self.column);
                changed = true;
                ui.close_menu();
            }
            if ui.button("Insert right").clicked() {
                self.insert_column(self.column + 1);
                changed = true;
                ui.close_menu();
            }
            ui.separator();
            if ui
                .add_enabled(self.column > 0, egui::Button::new("Move left"))
                .clicked()
            {
                self.swap_columns(self.column - 1);
                changed = true;
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    self.column + 1 < self.alignment.len(),
                    egui::Button::new("Move right"),
                )
                .clicked()
            {
                self.swap_columns(self.column + 1);
                changed = true;
                ui.close_menu();
            }
            if ui
                .add_enabled(self.alignment.len() > 1, egui::Button::new("Delete column"))
                .clicked()
            {
                for row in &mut self.rows {
                    row.remove(self.column);
                }
                self.alignment.remove(self.column);
                changed = true;
                self.column = self.column.min(self.alignment.len() - 1);
                self.focus_cell = true;
                ui.close_menu();
            }
        });
        ui.menu_button("Alignment", |ui| {
            crate::theme::menu_contents(ui, palette);
            for (value, label) in [
                (TableAlignment::Left, "Left"),
                (TableAlignment::Center, "Center"),
                (TableAlignment::Right, "Right"),
            ] {
                if ui
                    .selectable_value(&mut self.alignment[self.column], value, label)
                    .clicked()
                {
                    changed = true;
                    ui.close_menu();
                }
            }
        });
        ui.menu_button("Copy", |ui| {
            crate::theme::menu_contents(ui, palette);
            if ui.button("Markdown").clicked() {
                ui.ctx().copy_text(self.markdown());
                ui.close_menu();
            }
            if ui.button("Tab-separated values").clicked() {
                let text = self
                    .rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|cell| cell.replace(['\t', '\r', '\n'], " "))
                            .collect::<Vec<_>>()
                            .join("\t")
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(text);
                ui.close_menu();
            }
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_table_edits_with_alignment_escaped_pipes_and_surrounding_text() {
        let mut note = Note::new();
        let prefix = "# Čaj ☕\r\n\r\n";
        note.body = format!("{prefix}  Item | Count\r\n  :--- | ---:\r\n  Tea | 2\r\n\r\nTail");
        let target = TableTarget {
            start: prefix.chars().count(),
            row: 1,
            column: 0,
        };
        let mut table = TableEditor::new(&note, target).unwrap();
        assert_eq!(table.replacement(&note).unwrap(), None);

        table.rows[1][0] = "Tea | coffee".into();
        table.swap_columns(1);
        table.insert_row(2);
        table.rows[2][0] = "3".into();
        let result = table.replacement(&note).unwrap().unwrap();
        assert!(result.starts_with(prefix));
        assert!(result.ends_with("\r\n\r\nTail"));
        let lines: Vec<_> = result.strip_prefix(prefix).unwrap().split('\n').collect();
        let (rows, alignment) = markdown::table_rows(&lines, 0).unwrap();
        assert_eq!(rows, [["Count", "Item"], ["2", "Tea | coffee"], ["3", ""]]);
        assert_eq!(alignment, [TableAlignment::Right, TableAlignment::Left]);
    }

    #[test]
    fn leaves_a_note_alone_if_its_source_changed_after_opening() {
        let mut note = Note::new();
        note.body = "| Header |\n| --- |\n| Value |".to_owned();
        let table = TableEditor::new(
            &note,
            TableTarget {
                start: 0,
                row: 0,
                column: 0,
            },
        )
        .unwrap();
        note.body.insert_str(0, "Other text\n");
        assert!(table.replacement(&note).is_err());
    }
}
