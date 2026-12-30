use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{rand_core::RngCore, Aead, OsRng};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use argon2::Argon2;
use base64::Engine;
use chrono::{DateTime, Datelike, Local, Timelike, Utc};
use serde::{Deserialize, Serialize};

use crate::markdown;

pub const APP_NAME: &str = "Boar Note";
pub const VERSION: &str = "1.1.0";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    #[serde(default)]
    pub attachments: BTreeMap<String, crate::attachments::Attachment>,
    pub id: String,
    pub body: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub trashed: bool,
    /// Editable in the source, but protected from accidental edits. Unlike
    /// encryption this needs no password and stays searchable.
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub imported_html: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_filename: Option<String>,
    #[serde(skip)]
    html_markdown: std::sync::OnceLock<String>,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub cipher: Option<String>,
    #[serde(default)]
    pub locked_title: Option<String>,
    #[serde(default)]
    pub locked_tags: Vec<String>,
    #[serde(default)]
    pub created: DateTime<Utc>,
    #[serde(default)]
    pub modified: DateTime<Utc>,
    #[serde(skip)]
    pub unlocked: bool,
}

impl Note {
    pub fn new() -> Self {
        let now = Utc::now();
        Self {
            attachments: BTreeMap::new(),
            id: new_id(),
            body: String::new(),
            pinned: false,
            archived: false,
            trashed: false,
            read_only: false,
            imported_html: false,
            html_filename: None,
            html_markdown: Default::default(),
            encrypted: false,
            cipher: None,
            locked_title: None,
            locked_tags: Vec::new(),
            created: now,
            modified: now,
            unlocked: false,
        }
    }

    pub fn from_seed(id: &str, body: &str, days_ago: i64, minutes_ago: i64) -> Self {
        let now = Utc::now();
        let created = now - chrono::Duration::days(days_ago);
        let modified = now - chrono::Duration::minutes(minutes_ago);
        Self {
            attachments: BTreeMap::new(),
            id: id.to_string(),
            body: body.to_string(),
            pinned: false,
            archived: false,
            trashed: false,
            read_only: false,
            imported_html: false,
            html_filename: None,
            html_markdown: Default::default(),
            encrypted: false,
            cipher: None,
            locked_title: None,
            locked_tags: Vec::new(),
            created,
            modified,
            unlocked: false,
        }
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only || self.is_imported_html()
    }

    pub fn is_imported_html(&self) -> bool {
        self.imported_html || self.html_filename.is_some()
    }

    pub fn standalone_drawing_path(&self) -> Option<&str> {
        let (heading, rest) = self.body.split_once('\n')?;
        heading.strip_prefix("# ")?;
        let path = rest.trim().strip_prefix("![Drawing canvas](")?.strip_suffix(')')?;
        (path.is_empty() || (path.ends_with(".excalidraw.png") && crate::attachments::owner(path) == Some(self.id.as_str())))
            .then_some(path)
    }

    pub fn markdown(&self) -> &str {
        match &self.html_filename {
            Some(filename) if !self.body.is_empty() => self.html_markdown.get_or_init(|| {
                crate::html_import::to_markdown(&self.body, filename)
                    .unwrap_or_else(|_| format!("# {}", filename.replace(['\r', '\n'], " ")))
            }),
            _ => &self.body,
        }
    }

    pub fn clear_body(&mut self) {
        self.body.clear();
        self.html_markdown.take();
    }

    pub fn touch(&mut self) {
        self.modified = Utc::now();
        crate::attachments::reset_restored(self, self.modified);
    }

    pub fn title(&self) -> String {
        if self.encrypted && self.body.is_empty() {
            if let Some(t) = &self.locked_title {
                if !t.trim().is_empty() {
                    return t.clone();
                }
            }
            return "Encrypted note".to_string();
        }
        for line in self.markdown().lines() {
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            let t = t.trim_start_matches('#').trim();
            if !t.is_empty() {
                return truncate_chars(t, 120);
            }
        }
        "Untitled".to_string()
    }

    pub fn excerpt(&self) -> String {
        if self.encrypted && self.body.is_empty() {
            return "Locked note".to_string();
        }
        let mut lines = self.markdown().lines();
        let _ = lines.next();
        // The list preview shows the first prose block after the title, with
        // its Markdown markers and tags removed — the shape of Bear's rows.
        let rest: String = lines.collect::<Vec<_>>().join("\n");
        let mut plain = String::new();
        for block in markdown::blocks(&rest) {
            match block.kind {
                markdown::BlockKind::Heading(_, t)
                | markdown::BlockKind::Paragraph(t)
                | markdown::BlockKind::Quote(t)
                | markdown::BlockKind::Bullet { text: t, .. }
                | markdown::BlockKind::Numbered { text: t, .. }
                | markdown::BlockKind::Todo { text: t, .. } => {
                    plain = markdown::parse_inline(&t, false)
                        .into_iter()
                        .filter(|tok| !tok.style.tag)
                        .map(|tok| tok.text)
                        .collect();
                }
                markdown::BlockKind::Code { text, .. } => plain = text,
                markdown::BlockKind::Image { alt, .. } => plain = alt,
                markdown::BlockKind::Table(rows, _) => {
                    plain = rows.first().map(|r| r.join(" ")).unwrap_or_default();
                }
                markdown::BlockKind::Separator | markdown::BlockKind::Empty => continue,
            }
            if !plain.trim().is_empty() {
                break;
            }
        }
        let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        let plain = plain.replace(" .", ".").replace(" ,", ",");
        if plain.trim().is_empty() {
            "No additional text".to_string()
        } else {
            truncate_chars(plain.trim(), 180)
        }
    }

    pub fn tags(&self) -> Vec<String> {
        if self.encrypted && self.body.is_empty() {
            return self.locked_tags.clone();
        }
        markdown::tags_in_text(self.markdown())
    }

    pub fn word_count(&self) -> usize {
        markdown::word_count(self.markdown())
    }

    pub fn char_count(&self) -> usize {
        markdown::char_count(self.markdown())
    }

    pub fn char_count_no_spaces(&self) -> usize {
        markdown::char_count_no_spaces(self.markdown())
    }

    pub fn paragraph_count(&self) -> usize {
        markdown::paragraph_count(self.markdown())
    }

    pub fn read_seconds(&self) -> u64 {
        markdown::read_time_seconds(self.markdown())
    }

    pub fn read_time_label(&self) -> String {
        markdown::read_time_label(self.read_seconds())
    }

    pub fn read_time_compact(&self) -> String {
        markdown::read_time_compact(self.read_seconds())
    }

    pub fn has_open_todo(&self) -> bool {
        markdown::has_open_todo(self.markdown())
    }

    pub fn todo_counts(&self) -> (usize, usize) {
        markdown::todo_counts(self.markdown())
    }

    pub fn refresh_cipher(&mut self, password: &str) {
        if self.encrypted && !self.body.is_empty() {
            if let Ok(cipher) = encrypt_body(password, &self.body) {
                self.cipher = Some(cipher);
                self.locked_title = Some(self.title());
                self.locked_tags = markdown::tags_in_text(self.markdown());
            }
        }
    }

    pub fn seal(&mut self, password: &str) -> Result<(), String> {
        let cipher = encrypt_body(password, &self.body)?;
        self.locked_title = Some(self.title());
        self.locked_tags = markdown::tags_in_text(self.markdown());
        self.cipher = Some(cipher);
        self.clear_body();
        self.encrypted = true;
        self.unlocked = false;
        self.touch();
        Ok(())
    }

    pub fn unlock(&mut self, password: &str) -> Result<(), String> {
        let cipher = self
            .cipher
            .as_ref()
            .ok_or("This note has no password data.")?;
        let body = decrypt_body(password, cipher)?;
        self.html_markdown.take();
        self.body = body;
        self.unlocked = true;
        self.encrypted = true;
        Ok(())
    }
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

pub fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut rng = OsRng;
    let salt = rng.next_u64();
    format!("n{:x}{:x}", nanos, salt)
}

pub fn encrypt_body(password: &str, body: &str) -> Result<String, String> {
    if password.is_empty() {
        return Err("A password is required.".to_string());
    }
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), &salt, &mut key)
        .map_err(|_| "Could not derive an encryption key.".to_string())?;
    let cipher =
        Aes256Gcm::new_from_slice(&key).map_err(|_| "Could not start encryption.".to_string())?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let encrypted = cipher
        .encrypt(nonce, body.as_bytes())
        .map_err(|_| "Could not encrypt this note.".to_string())?;
    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(format!(
        "{}.{}.{}",
        b64.encode(salt),
        b64.encode(nonce_bytes),
        b64.encode(encrypted)
    ))
}

pub fn decrypt_body(password: &str, blob: &str) -> Result<String, String> {
    let parts: Vec<&str> = blob.split('.').collect();
    if parts.len() != 3 {
        return Err("This note's password data is damaged.".to_string());
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let salt = b64
        .decode(parts[0])
        .map_err(|_| "Damaged password data.".to_string())?;
    let nonce_bytes = b64
        .decode(parts[1])
        .map_err(|_| "Damaged password data.".to_string())?;
    let data = b64
        .decode(parts[2])
        .map_err(|_| "Damaged password data.".to_string())?;
    if salt.len() < 8 || nonce_bytes.len() != 12 {
        return Err("Damaged password data.".to_string());
    }
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), &salt, &mut key)
        .map_err(|_| "Could not derive the key.".to_string())?;
    let cipher =
        Aes256Gcm::new_from_slice(&key).map_err(|_| "Could not start decryption.".to_string())?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let plain = cipher
        .decrypt(nonce, data.as_ref())
        .map_err(|_| "That password does not open this note.".to_string())?;
    String::from_utf8(plain).map_err(|_| "The unlocked note is not valid text.".to_string())
}

/// The original's password strength rule, recovered from
/// `+[SFEncryptionStrings strengthScoreForPasswordString:]` (BearCore 0xa9874):
/// the password is scored by a bundled zxcvbn (the `passwordStrength:userInputs:`
/// call, selector at 0x28bc6f, whose `.score` is 0–4), the score picks one of
/// five labels from the table at 0x2b2440 — the first two entries are the same
/// word, so 0 and 1 both read "Weak", then "So-so", "Fair", "Strong" — and an
/// empty password shows no label at all (the empty-string check at 0x2b7ae8).
/// There is no minimum length; only the empty and the mismatch checks speak.
pub fn password_strength(password: &str) -> (u8, &'static str) {
    if password.is_empty() {
        return (0, "");
    }
    let score = zxcvbn_style_score(password);
    let label = match score {
        0..=1 => "Weak",
        2 => "So-so",
        3 => "Fair",
        _ => "Strong",
    };
    (score, label)
}

/// A compact zxcvbn-style guess estimate. Real zxcvbn matches dictionary
/// words, runs and repeats against frequency lists; this approximation keeps
/// its shape and thresholds (guesses below 10^3 → 0, 10^6 → 1, 10^8 → 2,
/// 10^10 → 3, above → 4) with a small common-password list, repeat and run
/// detection, and the character-pool entropy of what was actually typed.
fn zxcvbn_style_score(password: &str) -> u8 {
    const COMMON: [&str; 32] = [
        "123456", "password", "12345678", "qwerty", "123456789", "12345", "1234", "111111",
        "1234567", "dragon", "123123", "abc123", "iloveyou", "000000", "password1", "qwerty123",
        "monkey", "letmein", "welcome", "admin", "login", "sunshine", "master", "hello",
        "freedom", "whatever", "baseball", "shadow", "michael", "princess", "football", "ninja",
    ];
    let lower = password.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    if COMMON.contains(&lower.as_str()) {
        return 0;
    }
    // One character repeated: a handful of guesses at most.
    if chars.iter().all(|c| *c == chars[0]) {
        return 0;
    }
    // A short block repeated to the end ("abcabcabc"): as weak as the block.
    let mut unit = chars.len();
    for k in 1..chars.len() {
        if chars.len() % k == 0 && chars.chunks(k).all(|c| c == &chars[..k]) {
            unit = k;
            break;
        }
    }
    let mut pool = 0.0f64;
    if password.chars().any(|c| c.is_lowercase()) {
        pool += 26.0;
    }
    if password.chars().any(|c| c.is_ascii_uppercase()) {
        pool += 26.0;
    }
    if password.chars().any(|c| c.is_ascii_digit()) {
        pool += 10.0;
    }
    if password.chars().any(|c| !c.is_alphanumeric()) {
        pool += 33.0;
    }
    if pool == 0.0 {
        pool = 10.0;
    }
    // Straight runs like "abcd" or "4321", and keyboard rows, carry almost no
    // entropy beyond where they start.
    if unit <= 2 || is_sequence(&chars[..unit]) {
        return 0;
    }
    let exponent = unit as f64 * pool.log10();
    match exponent {
        e if e < 3.0 => 0,
        e if e < 6.0 => 1,
        e if e < 8.0 => 2,
        e if e < 10.0 => 3,
        _ => 4,
    }
}

/// True when the characters step by one in either direction ("cdef", "9876").
fn is_sequence(chars: &[char]) -> bool {
    if chars.len() < 2 {
        return true;
    }
    let step = chars[1] as i32 - chars[0] as i32;
    if step != 1 && step != -1 {
        return false;
    }
    chars.windows(2).all(|w| w[1] as i32 - w[0] as i32 == step)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncProvider {
    #[default]
    Dropbox,
    S3,
    #[serde(rename = "icloud")]
    ICloud,
}

impl SyncProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dropbox => "Dropbox",
            Self::S3 => "S3-compatible storage",
            Self::ICloud => "iCloud",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncSettings {
    #[serde(default)]
    pub provider: SyncProvider,
    #[serde(default)]
    pub dropbox_folder: Option<String>,
    #[serde(default)]
    pub(crate) icloud_location: Option<crate::icloud::Location>,
    #[serde(default)]
    pub s3: crate::s3::Settings,
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub connected: bool,
    #[serde(default = "default_true")]
    pub auto_sync: bool,
    #[serde(default = "default_sync_interval")]
    pub interval_secs: u64,
    #[serde(default)]
    pub last_sync: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_message: String,
}

fn default_true() -> bool {
    true
}
fn default_sync_interval() -> u64 {
    60
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            provider: SyncProvider::default(),
            dropbox_folder: None,
            icloud_location: None,
            s3: crate::s3::Settings::default(),
            account: String::new(),
            connected: false,
            auto_sync: true,
            interval_secs: 60,
            last_sync: None,
            last_message: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarFilter {
    Today,
    ThisWeek,
    ThisMonth,
    ThisYear,
    Untagged,
    Todo,
    Locked,
    Pinned,
}

fn default_sidebar_filters() -> BTreeSet<SidebarFilter> {
    [SidebarFilter::Today, SidebarFilter::ThisWeek, SidebarFilter::Locked, SidebarFilter::Pinned].into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_sidebar_filters")]
    pub sidebar_filters: BTreeSet<SidebarFilter>,
    #[serde(default = "default_light_theme")]
    pub theme_light: String,
    #[serde(default = "default_dark_theme")]
    pub theme_dark: String,
    /// Manual choice is independent of the two automatic-appearance slots.
    /// None preserves libraries saved before this field existed.
    #[serde(default)]
    pub active_theme: Option<String>,
    #[serde(default)]
    pub custom_themes: Vec<crate::theme::Palette>,
    #[serde(default = "default_true")]
    pub follow_system: bool,
    #[serde(default = "default_font")]
    pub font_choice: String,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_line_height")]
    pub line_height: f32,
    #[serde(default = "default_line_width")]
    pub line_width: String,
    #[serde(default = "default_paragraph_spacing")]
    pub paragraph_spacing: f32,
    #[serde(default)]
    pub typewriter: bool,
    #[serde(default)]
    pub focus_mode: bool,
    #[serde(default)]
    pub preview: bool,
    #[serde(default = "default_true", alias = "dim_markers")]
    pub live_preview: bool,
    #[serde(default)]
    pub fold_completed: bool,
    #[serde(default)]
    pub auto_sort_todos: bool,
    #[serde(default = "default_true")]
    pub show_stats: bool,
    #[serde(default = "default_true")]
    pub show_word_count: bool,
    #[serde(default)]
    pub show_char_count: bool,
    #[serde(default)]
    pub spell_check: bool,
    #[serde(default = "default_true")]
    pub smart_quotes: bool,
    #[serde(default = "default_autosave")]
    pub autosave_secs: u64,
    #[serde(default = "default_true")]
    pub pro_unlocked: bool,
    #[serde(skip)]
    pub sync: SyncSettings,
}

fn default_light_theme() -> String {
    "Moss".to_string()
}
fn default_dark_theme() -> String {
    "Moss Dark".to_string()
}
fn default_font() -> String {
    "System".to_string()
}
fn default_font_size() -> f32 {
    13.0
}
fn default_line_height() -> f32 {
    1.7
}
fn default_line_width() -> String {
    "Medium".to_string()
}
fn default_paragraph_spacing() -> f32 {
    1.0
}
/// Bear's `markForAutoSave` loads `2.0` before scheduling its timer.
pub const BEAR_AUTOSAVE_SECONDS: u64 = 2;

fn default_autosave() -> u64 {
    // Bear's -[SFNoteEditorViewController markForAutoSave] schedules its save
    // timer with fmov d0, #2.0 (two seconds).
    BEAR_AUTOSAVE_SECONDS
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sidebar_filters: default_sidebar_filters(),
            theme_light: default_light_theme(),
            theme_dark: default_dark_theme(),
            active_theme: None,
            custom_themes: Vec::new(),
            follow_system: true,
            font_choice: default_font(),
            font_size: default_font_size(),
            line_height: default_line_height(),
            line_width: default_line_width(),
            paragraph_spacing: default_paragraph_spacing(),
            typewriter: false,
            focus_mode: false,
            preview: false,
            live_preview: true,
            fold_completed: false,
            auto_sort_todos: false,
            show_stats: true,
            show_word_count: true,
            show_char_count: false,
            spell_check: false,
            smart_quotes: true,
            autosave_secs: default_autosave(),
            pro_unlocked: true,
            sync: SyncSettings::default(),
        }
    }
}

impl Settings {
    pub fn reset_editor_preferences(&mut self) {
        let defaults = Self::default();
        self.font_choice = defaults.font_choice;
        self.font_size = defaults.font_size;
        self.line_height = defaults.line_height;
        self.line_width = defaults.line_width;
        self.autosave_secs = defaults.autosave_secs;
        self.typewriter = defaults.typewriter;
        self.focus_mode = defaults.focus_mode;
        self.preview = defaults.preview;
        self.live_preview = defaults.live_preview;
    }

    pub fn theme_name(&self, system_dark: bool) -> &str {
        let name = if self.follow_system && system_dark {
            &self.theme_dark
        } else if self.follow_system {
            &self.theme_light
        } else {
            self.active_theme.as_deref().unwrap_or(&self.theme_light)
        };
        if self.themes().any(|theme| theme.name.eq_ignore_ascii_case(name)) {
            name
        } else if system_dark {
            "Moss Dark"
        } else {
            "Moss"
        }
    }

    pub fn themes(&self) -> impl Iterator<Item = &crate::theme::Palette> {
        crate::theme::THEMES.iter().chain(&self.custom_themes)
    }

    pub fn palette(&self, system_dark: bool) -> crate::theme::Palette {
        let name = self.theme_name(system_dark);
        self.themes().find(|theme| theme.name.eq_ignore_ascii_case(name))
            .cloned().unwrap_or_else(|| crate::theme::by_name(name))
    }

    pub fn duplicate_theme(&mut self, source: &crate::theme::Palette) -> String {
        let name = (1..).map(|number| format!("Custom {number}"))
            .find(|name| !self.themes().any(|theme| theme.name.eq_ignore_ascii_case(name)))
            .expect("custom theme numbers are available");
        let mut copy = source.clone();
        copy.name = name.clone().into();
        self.custom_themes.push(copy);
        self.select_theme(&name);
        name
    }

    pub fn update_custom_theme(&mut self, current: &str, name: &str, dark: bool) -> Result<(), &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a theme name.");
        }
        if self.themes().any(|theme| theme.name != current && theme.name.eq_ignore_ascii_case(name)) {
            return Err("A theme already uses this name.");
        }
        let theme = self.custom_themes.iter_mut().find(|theme| theme.name == current)
            .ok_or("Theme not found.")?;
        let old_dark = theme.dark;
        theme.name = name.to_owned().into();
        theme.set_appearance(dark);

        let was_active = self.active_theme.as_deref() == Some(current);
        if was_active {
            self.active_theme = Some(name.to_owned());
        }
        if old_dark == dark {
            for slot in [&mut self.theme_light, &mut self.theme_dark] {
                if slot == current {
                    *slot = name.to_owned();
                }
            }
        } else {
            let (old_slot, new_slot, fallback) = if old_dark {
                (&mut self.theme_dark, &mut self.theme_light, default_dark_theme())
            } else {
                (&mut self.theme_light, &mut self.theme_dark, default_light_theme())
            };
            let was_in_slot = old_slot == current;
            if was_in_slot {
                *old_slot = fallback;
            }
            if was_active || was_in_slot {
                *new_slot = name.to_owned();
            }
        }
        Ok(())
    }

    pub fn delete_custom_theme(&mut self, name: &str) -> bool {
        let Some(index) = self.custom_themes.iter().position(|theme| theme.name == name) else {
            return false;
        };
        let removed = self.custom_themes.remove(index);
        if self.theme_light == name {
            self.theme_light = default_light_theme();
        }
        if self.theme_dark == name {
            self.theme_dark = default_dark_theme();
        }
        if self.active_theme.as_deref() == Some(name) {
            self.active_theme = Some(if removed.dark { self.theme_dark.clone() } else { self.theme_light.clone() });
        }
        true
    }

    pub fn select_theme(&mut self, name: &str) {
        let Some((name, dark)) = self.themes().find(|theme| theme.name.eq_ignore_ascii_case(name))
            .map(|theme| (theme.name.to_string(), theme.dark)) else {
            return;
        };
        if dark {
            self.theme_dark = name.clone();
        } else {
            self.theme_light = name.clone();
        }
        self.active_theme = Some(name);
        self.follow_system = false;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedNote {
    pub id: String,
    pub modified: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Store {
    #[serde(default = "store_version")]
    pub version: u32,
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub deleted: Vec<DeletedNote>,
    #[serde(default)]
    pub tag_icons: BTreeMap<String, String>,
    #[serde(default)]
    pub device_name: String,
}

fn store_version() -> u32 {
    1
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: 1,
            notes: Vec::new(),
            settings: Settings::default(),
            deleted: Vec::new(),
            tag_icons: BTreeMap::new(),
            device_name: device_name(),
        }
    }
}

/// Where versions before the Boar rename kept the library.
fn legacy_data_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("app", "Den", "Den")
        .map(|d| d.data_dir().to_path_buf())
}

fn copy_dir_all(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub const DEFAULT_WORKSPACE: &str = "default";
thread_local! {
    static WORKER_WORKSPACE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Only for a dedicated workspace worker that exits after the operation.
pub fn set_worker_workspace(id: &str) {
    assert!(valid_workspace_id(id));
    WORKER_WORKSPACE.with(|active| *active.borrow_mut() = Some(id.to_owned()));
}

static WORKSPACE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Workspaces {
    pub active: String,
    pub entries: Vec<Workspace>,
}

impl Default for Workspaces {
    fn default() -> Self {
        Self {
            active: DEFAULT_WORKSPACE.into(),
            entries: vec![Workspace { id: DEFAULT_WORKSPACE.into(), name: "Default".into() }],
        }
    }
}

impl Workspaces {
    pub fn load() -> Self {
        Self::try_load().unwrap_or_default()
    }

    pub fn try_load() -> Result<Self, String> {
        let path = base_data_dir().join("workspaces.json");
        let mut list: Self = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
        };
        let mut ids = BTreeSet::new();
        list.entries.retain(|entry| valid_workspace_id(&entry.id) && ids.insert(entry.id.clone()));
        if !ids.contains(DEFAULT_WORKSPACE) {
            list.entries.insert(0, Self::default().entries.remove(0));
        }
        if !list.entries.iter().any(|entry| entry.id == list.active) {
            list.active = DEFAULT_WORKSPACE.into();
        }
        Ok(list)
    }

    pub fn save(&self) -> Result<(), String> {
        write_atomic(&base_data_dir().join("workspaces.json"), &serde_json::to_vec(self).map_err(|error| error.to_string())?)
    }

    pub fn current(&self) -> &Workspace {
        self.entries.iter().find(|entry| entry.id == self.active).expect("active workspace is registered")
    }
}

pub fn valid_workspace_id(id: &str) -> bool {
    id == DEFAULT_WORKSPACE || (id.len() == 32 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

pub fn new_workspace_id() -> String {
    let mut random = [0; 16];
    OsRng.fill_bytes(&mut random);
    random.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn workspace_id() -> String {
    if let Some(id) = WORKER_WORKSPACE.with(|active| active.borrow().clone()) { return id; }
    let active = WORKSPACE.lock().unwrap();
    if active.is_empty() { DEFAULT_WORKSPACE.into() } else { active.clone() }
}

pub fn set_workspace(id: &str) {
    assert!(valid_workspace_id(id));
    *WORKSPACE.lock().unwrap() = id.into();
}

pub fn workspace_directory(id: &str) -> PathBuf {
    assert!(valid_workspace_id(id));
    let root = base_data_dir();
    if id == DEFAULT_WORKSPACE { root } else { root.join("workspaces").join(id) }
}

pub fn load_preferences() -> Settings {
    fs::read(base_data_dir().join("preferences.json")).ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub fn save_preferences(settings: &Settings) -> Result<(), String> {
    write_atomic(&base_data_dir().join("preferences.json"), &serde_json::to_vec(settings).map_err(|error| error.to_string())?)
}

pub fn load_sync_settings() -> SyncSettings {
    load_workspace_sync_settings(&workspace_id())
}

pub fn load_workspace_sync_settings(workspace: &str) -> SyncSettings {
    fs::read(workspace_directory(workspace).join("sync.json")).ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub fn save_sync_settings(settings: &SyncSettings) -> Result<(), String> {
    save_workspace_sync_settings(&workspace_id(), settings)
}

pub fn save_workspace_sync_settings(workspace: &str, settings: &SyncSettings) -> Result<(), String> {
    let bytes = serde_json::to_vec(settings).map_err(|error| error.to_string())?;
    write_atomic(&workspace_directory(workspace).join("sync.json"), &bytes)
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().ok_or("Missing destination directory.")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    tmp.write_all(bytes).map_err(|error| error.to_string())?;
    tmp.as_file().sync_all().map_err(|error| error.to_string())?;
    tmp.persist(path).map_err(|error| error.to_string())?;
    Ok(())
}

pub fn data_dir() -> PathBuf { workspace_directory(&workspace_id()) }

fn base_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("DEN_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(dirs) = directories::ProjectDirs::from("app", "Boar", "Boar") {
        let dir = dirs.data_dir().to_path_buf();
        // One-time migration: notes and attachments.
        // Copy, not move, so an interrupted first run can never lose the
        // original library.
        if !dir.join("library.json").exists() {
            if let Some(old) = legacy_data_dir() {
                if old.join("library.json").exists() {
                    let _ = copy_dir_all(&old, &dir);
                }
            }
        }
        return dir;
    }
    PathBuf::from(".boar")
}

pub fn open_library_lock() -> std::io::Result<fs::File> {
    let directory = workspace_directory(DEFAULT_WORKSPACE);
    fs::create_dir_all(&directory)?;
    fs::File::options().write(true).create(true).truncate(false).open(directory.join("library.lock"))
}

pub fn lock_library() -> std::io::Result<fs::File> {
    let lock = open_library_lock()?;
    lock.lock()?;
    Ok(lock)
}

pub fn store_path() -> PathBuf {
    data_dir().join("library.json")
}

pub fn load_last_open_note() -> Option<String> {
    fs::read_to_string(data_dir().join("last-open-note")).ok()
}

pub fn save_last_open_note(id: &str) -> Result<(), String> {
    write_atomic(&data_dir().join("last-open-note"), id.as_bytes())
}

pub fn device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "This computer".to_string())
}

impl Store {
    pub fn load_or_seed(demo: bool) -> Self {
        if !demo {
            if let Ok(text) = fs::read_to_string(store_path()) {
                if let Ok(mut store) = serde_json::from_str::<Store>(&text) {
                    if store.device_name.is_empty() {
                        store.device_name = device_name();
                    }
                    let old_count = store.notes.len();
                    store.notes.retain(|note| !is_retired_sample(note));
                    let mut rebranded = store.notes.len() != old_count;
                    for note in &mut store.notes {
                        note.unlocked = false;
                        if note.encrypted && note.cipher.is_none() {
                            note.encrypted = false;
                        }
                        // The built-in sample notes were written by earlier
                        // builds and still carried the old name. Rebrand only
                        // those, never notes the person wrote.
                        if note.id.starts_with("seed-") {
                            let rebrand = |text: &str| text
                                .replace("Welcome to Den", "Welcome to Boar Note")
                                .replace("Den's", "Boar's")
                                .replace("Den is", "Boar is")
                                .replace("Den files", "Boar files")
                                .replace("Den merges", "Boar merges")
                                .replace("#den", "#boar")
                                .replace("projects/den", "projects/boar");
                            let body = rebrand(&note.body);
                            if body != note.body {
                                note.body = body;
                                rebranded = true;
                            }
                            if let Some(title) = &mut note.locked_title {
                                let t = rebrand(title);
                                if t != *title {
                                    *title = t;
                                    rebranded = true;
                                }
                            }
                            for tag in &mut note.locked_tags {
                                let lower = tag.to_lowercase();
                                if lower == "den" {
                                    *tag = "boar".to_string();
                                    rebranded = true;
                                } else if lower.starts_with("den/") {
                                    *tag = format!("boar{}", &tag[3..]);
                                    rebranded = true;
                                }
                            }
                        }
                    }
                    if rebranded {
                        let _ = store.try_save();
                    }
                    return store;
                }
            }
        }
        Self {
            notes: if demo || workspace_id() == DEFAULT_WORKSPACE { seed_notes(demo) } else { Vec::new() },
            ..Self::default()
        }
    }

    pub fn restore_welcome_note(&mut self) {
        let mut welcome = welcome_note();
        welcome.touch();
        for deletion in self.deleted.iter().filter(|deletion| deletion.id == WELCOME_NOTE_ID) {
            welcome.modified = welcome.modified.max(deletion.modified + chrono::Duration::nanoseconds(1));
        }
        self.deleted.retain(|deletion| deletion.id != WELCOME_NOTE_ID);
        if let Some(note) = self.note_mut(WELCOME_NOTE_ID) {
            welcome.created = note.created;
            welcome.attachments = note.attachments.clone();
            welcome.attachments = crate::attachments::scan(&welcome, Utc::now());
            welcome.modified = welcome.modified.max(note.modified + chrono::Duration::nanoseconds(1));
            *note = welcome;
        } else {
            self.notes.push(welcome);
        }
    }

    pub fn save(&self) {
        if let Err(err) = self.try_save() {
            eprintln!("Could not save library: {err}");
        }
    }

    pub fn disk_copy(&self) -> Self {
        let mut copy = self.clone();
        for note in &mut copy.notes {
            if note.encrypted {
                note.clear_body();
                note.unlocked = false;
            }
        }
        copy
    }

    pub fn try_save(&self) -> Result<(), String> {
        self.try_save_to(&store_path())
    }

    pub fn try_save_to(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&self.disk_copy()).map_err(|error| error.to_string())?;
        write_atomic(path, &bytes)
    }

    pub fn note(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    pub fn note_mut(&mut self, id: &str) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.id == id)
    }

    pub fn remove_note(&mut self, id: &str) {
        let note = self.note(id);
        let now = note.map_or_else(Utc::now, |note| Utc::now().max(note.modified + chrono::Duration::nanoseconds(1)));
        let paths: Vec<_> = note.into_iter().flat_map(|note| note.attachments.keys())
            .filter(|path| crate::attachments::owner(path) == Some(id))
            .cloned().collect();
        self.notes.retain(|n| n.id != id);
        self.deleted.retain(|entry| entry.id != id && !paths.contains(&entry.id));
        self.deleted.extend(paths.into_iter().chain([id.to_string()])
            .map(|id| DeletedNote { id, modified: now }));
    }
}

// Remove the untouched stock note from older libraries. Users may have
// edited or replaced its content, so only remove known sample text.
pub(crate) fn is_retired_sample(note: &Note) -> bool {
    use sha2::{Digest, Sha256};

    if note.id != "seed-pro" || note.encrypted {
        return false;
    }
    let digest = format!("{:x}", Sha256::digest(note.body.as_bytes()));
    matches!(digest.as_str(),
        "cf5d59cf8def98755db2cd815db6e354324c2bb3531bf20425dfd113f8cffcce"
        | "9abddbebe7a7c38a3754adf94fa09a252ec56b34ad00c44ff00527845521bf1f"
        | "aabd7332aeda236eec3ea5b81abee3abaeddaa50fc2581a24cdf83b0f098a422"
    )
}

pub const WELCOME_NOTE_ID: &str = "seed-welcome";
pub const WELCOME_NOTE_BODY: &str = include_str!("../fixtures/welcome.md");
pub const WELCOME_IMAGE_PATH: &str = "assets/boarnote-welcome.png";

pub fn install_welcome_image() -> std::io::Result<()> {
    let dir = data_dir();
    let path = dir.join(WELCOME_IMAGE_PATH);
    if path.is_file() {
        return Ok(());
    }
    fs::create_dir_all(dir.join("assets"))?;
    fs::write(path, include_bytes!("../assets/Boar.iconset/icon_256x256.png"))
}

fn welcome_note() -> Note {
    let mut note = Note::from_seed(WELCOME_NOTE_ID, WELCOME_NOTE_BODY, 0, 0);
    note.pinned = true;
    // Match iOS so a fresh install cannot overwrite the synced guide.
    note.created = DateTime::UNIX_EPOCH;
    note.modified = note.created;
    note
}

fn seed_notes(demo: bool) -> Vec<Note> {
    let welcome = welcome_note();
    if !demo {
        return vec![welcome];
    }
    vec![
        welcome,
        Note::from_seed(
            "seed-tags",
            "# A guide to tags\n\nTags live inside your writing. Type #work or #journal/2026 and Boar Note files the note for you.\n\n#guide/tags #guide\n\nYou can nest tags with slashes. A parent tag gathers everything below it, so #guide also finds this note.\n\nTry these:\n\n#projects/boar #projects/reading #ideas\n\nSelect a tag in the sidebar to see every note beneath it.",
            9,
            90,
        ),
        Note::from_seed(
            "seed-markdown",
            "# Markdown cookbook\n\nA short tour of what the editor understands.\n\n## Text\n\n**Bold**, *italic*, ~underline~, ~~strikethrough~~, `inline code`, and ==a highlight==.\n\n## Lists\n\n- A bullet\n- Another bullet\n  - Nested a little deeper\n\n1. First step\n2. Second step\n\n- [ ] An open task\n- [x] A finished task\n\n## Blocks\n\n> A quote sits quietly in the margin.\n\n```rust\nfn main() {\n    println!(\"Hello from a code block\");\n}\n```\n\n| Tool | Purpose |\n| --- | --- |\n| Tags | Find notes |\n| Search | Find words |\n\n---\n\nLinks look like [a website](https://example.com) and wiki links look like [[A guide to tags]].\n\n#guide/markdown #guide",
            7,
            200,
        ),
        Note::from_seed(
            "seed-today",
            "# Today\n\nA few small things for today. Keep the list short enough to finish.\n\n- [ ] Water the plants\n- [ ] Reply to Sam\n- [x] Make coffee\n- [ ] Read ten pages\n\n#journal #today\n\nIf a task is still here tomorrow, move it or let it go.",
            1,
            35,
        ),
        Note::from_seed(
            "seed-reading",
            "# Reading list\n\nBooks and articles worth a slower look.\n\n#reading\n\n- *The Art of Noticing* — Rob Walker\n- *How to Do Nothing* — Jenny Odell\n- [The Web's Grain](https://frankchimero.com/blog/2015/the-webs-grain/) — Frank Chimero\n- [A note about links](https://example.com/links)\n\n- [ ] Find a quiet hour on Sunday\n- [ ] Add one note for each chapter",
            4,
            320,
        ),
        Note::from_seed(
            "seed-garden",
            "# Ideas for the garden\n\nThe north bed gets shade until noon. The herbs are happier near the kitchen door.\n\n#ideas #home/garden\n\n- [ ] Measure the empty bed\n- [ ] Start basil and parsley indoors\n- [ ] Build a small trellis for the peas\n- [x] Order compost\n\n## A sketch in words\n\nAlong the fence: rosemary, thyme, oregano. In the middle: tomatoes and marigolds. At the path: lavender.\n\nSee also [[Reading list]] and [[Today]].",
            2,
            15,
        ),
    ]
}

#[derive(Clone, Debug)]
pub struct TagInfo {
    pub name: String,
    pub key: String,
    pub depth: usize,
    pub count: usize,
    pub has_children: bool,
    pub pinned: bool,
    pub icon: Option<String>,
}

/// Every full tag plus the parent paths it creates, with a note count that
/// includes descendants, as the sidebar shows.
pub fn tag_tree(store: &Store) -> Vec<TagInfo> {
    let mut map: BTreeMap<String, (String, usize, bool)> = BTreeMap::new();
    for note in &store.notes {
        if note.trashed || note.archived {
            continue;
        }
        let mut seen = BTreeSet::new();
        for tag in note.tags() {
            let full = markdown::normalize_tag(&tag);
            if full.is_empty() {
                continue;
            }
            let mut parts: Vec<&str> = full.split('/').filter(|s| !s.is_empty()).collect();
            while !parts.is_empty() {
                let path = parts.join("/");
                if seen.insert(path.to_lowercase()) {
                    let entry = map
                        .entry(path.to_lowercase())
                        .or_insert_with(|| (path.clone(), 0, false));
                    entry.1 += 1;
                }
                parts.pop();
            }
        }
    }
    // has_children
    let keys: Vec<String> = map.keys().cloned().collect();
    for key in &keys {
        let prefix = format!("{key}/");
        if keys.iter().any(|k| k.starts_with(&prefix)) {
            if let Some(v) = map.get_mut(key) {
                v.2 = true;
            }
        }
    }
    let mut out: Vec<TagInfo> = map
        .into_iter()
        .map(|(key, (name, count, has_children))| {
            let depth = name.matches('/').count();
            TagInfo {
                name: name.clone(),
                key: key.clone(),
                depth,
                count,
                has_children,
                pinned: false,
                icon: store.tag_icons.get(&key).cloned(),
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// The note list's timestamp, in the wording the original uses: "Just now",
/// "4 minutes ago", "An hour ago", "10 hours ago", "Yesterday", "2 days ago",
/// then an abbreviated date for older notes.
pub fn format_short_date(dt: DateTime<Utc>) -> String {
    let local = dt.with_timezone(&Local);
    let now = Local::now();
    let elapsed = now.signed_duration_since(local);
    let minutes = elapsed.num_minutes().max(0);
    let hours = elapsed.num_hours();
    let days = elapsed.num_days();
    if minutes <= 0 {
        "Just now".to_string()
    } else if minutes == 1 {
        "A minute ago".to_string()
    } else if minutes < 60 {
        format!("{minutes} minutes ago")
    } else if hours == 1 {
        "An hour ago".to_string()
    } else if hours < 24 {
        format!("{hours} hours ago")
    } else if days <= 1 {
        "Yesterday".to_string()
    } else if days < 7 {
        format!("{days} days ago")
    } else if local.format("%Y").to_string() == now.format("%Y").to_string() {
        format!("{} {}", local.format("%b"), local.day())
    } else {
        format!("{} {}, {}", local.format("%b"), local.day(), local.format("%Y"))
    }
}

/// The original's statistics popover formats the Modified and Created dates
/// with one NSDateFormatter set to dateStyle 2 (medium) and timeStyle 1
/// (short) — the `setDateStyle:`/`setTimeStyle:` calls in `sub_1000baef8`,
/// the body of `-[NoteEditorToolbarViewController
/// textStatisticsWithViewController:willDisplay:]` at 0x1000b9b74 — so the
/// shape is "Dec 2, 2026 at 10:04 PM": abbreviated month, no zero padding,
/// 12-hour clock with a meridiem.
pub fn format_long_date(dt: DateTime<Utc>) -> String {
    let local = dt.with_timezone(&Local);
    let (is_pm, hour) = local.hour12();
    let meridiem = if is_pm { "PM" } else { "AM" };
    format!(
        "{} {}, {} at {}:{:02} {}",
        local.format("%b"),
        local.day(),
        local.format("%Y"),
        hour,
        local.minute(),
        meridiem
    )
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if path == "~" {
        if let Some(home) = directories::BaseDirs::new() {
            return home.home_dir().to_path_buf();
        }
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = directories::BaseDirs::new() {
            return home.home_dir().join(rest);
        }
    }
    PathBuf::from(path)
}

pub fn is_safe_file(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_ids_use_a_separate_safe_directory() {
        let id = new_workspace_id();
        assert!(valid_workspace_id(&id));
        assert_ne!(id, new_workspace_id());
        assert_eq!(workspace_directory(&id), workspace_directory(DEFAULT_WORKSPACE).join("workspaces").join(id));
        assert!(!valid_workspace_id("../outside"));
        assert!(!valid_workspace_id(""));
        assert_eq!(Workspaces::default().current().id, DEFAULT_WORKSPACE);
    }


    #[test]
    fn resetting_editor_preferences_leaves_theme_and_sync_settings_intact() {
        let mut settings = Settings::default();
        settings.select_theme("Dracula");
        settings.sync.interval_secs = 75;
        settings.font_choice = "Monospace".into();
        settings.font_size = 21.0;
        settings.line_height = 2.0;
        settings.line_width = "Wide".into();
        settings.autosave_secs = 9;
        settings.typewriter = true;
        settings.focus_mode = true;
        settings.preview = true;
        settings.live_preview = false;

        settings.reset_editor_preferences();

        assert_eq!(settings.theme_name(false), "Dracula");
        assert_eq!(settings.sync.interval_secs, 75);
        assert_eq!(settings.font_choice, "System");
        assert_eq!((settings.font_size, settings.line_height), (13.0, 1.7));
        assert_eq!(settings.line_width, "Medium");
        assert_eq!(settings.autosave_secs, default_autosave());
        assert!(!settings.typewriter && !settings.focus_mode && !settings.preview);
        assert!(settings.live_preview);
    }

    #[test]
    fn new_library_has_one_sample_note_with_demo_tags() {
        let notes = seed_notes(false);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, WELCOME_NOTE_ID);
        assert_eq!(notes[0].tags(), ["start-here", "projects/boarnote"]);
    }

    #[test]
    fn restores_the_welcome_note_from_trash_and_after_deletion() {
        let mut store = Store::default();
        let mut welcome = welcome_note();
        welcome.body = "Customized".into();
        welcome.trashed = true;
        store.notes = vec![welcome];
        store.restore_welcome_note();
        assert_eq!(store.notes.len(), 1);
        assert_eq!(store.notes[0].body, WELCOME_NOTE_BODY);
        assert!(store.notes[0].pinned);
        assert!(!store.notes[0].trashed);

        store.remove_note(WELCOME_NOTE_ID);
        let deleted_at = store.deleted[0].modified;
        store.restore_welcome_note();
        let restored = store.note(WELCOME_NOTE_ID).unwrap();
        assert!(restored.modified > deleted_at);
        assert!(store.deleted.is_empty());
    }

    #[test]
    fn custom_themes_copy_the_active_palette_and_survive_serialization() {
        let mut settings = Settings::default();
        settings.select_theme("Moss Dark");
        let original = settings.palette(false);
        let first = settings.duplicate_theme(&original);
        assert_eq!(first, "Custom 1");
        let mut copy = settings.palette(false);
        assert_eq!(copy.name, "Custom 1");
        assert_eq!(copy.heading(), original.heading());
        copy.name = original.name.clone();
        assert_eq!(copy, original);
        assert_eq!(settings.theme_dark, "Custom 1");

        use eframe::egui::Color32;
        let theme = &mut settings.custom_themes[0];
        let before = theme.clone();
        theme.accent = Color32::from_rgb(240, 40, 100);
        theme.highlight = Color32::WHITE;
        theme.derive_colors(&before);
        assert_ne!(theme.selection, before.selection);
        assert_eq!(theme.highlight_text, Color32::BLACK);
        assert_eq!(theme.sidebar_bg, before.sidebar_bg);
        let edited = theme.clone();
        assert_eq!(settings.duplicate_theme(&edited), "Custom 2");

        let saved = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.custom_themes, settings.custom_themes);
        assert_eq!(restored.palette(false).name, "Custom 2");
        assert_eq!(restored.palette(false).accent, edited.accent);
        assert_eq!(restored.themes().last().unwrap().name, "Custom 2");
    }

    #[test]
    fn renaming_moving_and_deleting_a_custom_theme_updates_selection() {
        let mut settings = Settings::default();
        let name = settings.duplicate_theme(&crate::theme::by_name("Moss"));
        assert!(settings.update_custom_theme(&name, " moss DARK ", false).is_err());
        assert!(settings.update_custom_theme(&name, " ", false).is_err());
        settings.update_custom_theme(&name, "Reading paper", false).unwrap();
        assert_eq!(settings.theme_light, "Reading paper");
        assert_eq!(settings.active_theme.as_deref(), Some("Reading paper"));

        settings.update_custom_theme("Reading paper", "Night reading", true).unwrap();
        assert_eq!(settings.theme_light, "Moss");
        assert_eq!(settings.theme_dark, "Night reading");
        assert_eq!(settings.palette(false).name, "Night reading");
        assert!(settings.palette(false).dark);
        assert!(!settings.delete_custom_theme("Moss"));
        assert!(settings.delete_custom_theme("Night reading"));
        assert_eq!(settings.theme_dark, "Moss Dark");
        assert_eq!(settings.palette(false).name, "Moss Dark");
    }

    #[test]
    fn unavailable_theme_uses_the_moss_palette_for_the_system_appearance() {
        let mut settings = Settings::default();
        settings.follow_system = false;
        settings.active_theme = Some("Unavailable".into());
        assert_eq!(settings.theme_name(false), "Moss");
        assert_eq!(settings.theme_name(true), "Moss Dark");
    }

    #[test]
    fn a_manual_dark_choice_is_used_without_following_the_system() {
        let mut settings = Settings::default();
        assert_eq!(settings.theme_name(false), "Moss");
        assert_eq!(settings.theme_name(true), "Moss Dark");
        assert_eq!((settings.font_size, settings.line_height), (13.0, 1.7));
        settings.select_theme("One Dark");
        assert_eq!(settings.theme_name(false), "One Dark");
        assert_eq!(settings.theme_name(true), "One Dark");
        assert!(!settings.follow_system);
        assert_eq!(settings.theme_dark, "One Dark");
        settings.select_theme("Solarized Light");
        assert_eq!(settings.theme_name(true), "Solarized Light");
        settings.follow_system = true;
        assert_eq!(settings.theme_name(false), "Solarized Light");
        assert_eq!(settings.theme_name(true), "One Dark");
    }

    #[test]
    fn encryption_round_trip() {
        let blob = encrypt_body("correct horse battery staple", "A private note").unwrap();
        assert_ne!(blob, "A private note");
        assert_eq!(decrypt_body("correct horse battery staple", &blob).unwrap(), "A private note");
        assert!(decrypt_body("wrong password", &blob).is_err());
    }

    #[test]
    fn note_statistics() {
        let mut n = Note::new();
        n.body = "# Title\n\nOne two three.\n\n- [x] Done\n- [ ] Open".into();
        assert_eq!(n.title(), "Title");
        assert_eq!(n.word_count(), 6);
        assert_eq!(n.paragraph_count(), 4);
        assert!(n.has_open_todo());
        assert_eq!(n.todo_counts(), (1, 2));
        assert_eq!(n.read_seconds(), 1);
        assert_eq!(n.read_time_label(), "1s Read Time");
    }

    #[test]
    fn long_date_is_medium_date_short_time() {
        // The original's popover formats with NSDateFormatter dateStyle 2
        // (medium) + timeStyle 1 (short): "Dec 2, 2026 at 10:04 PM" —
        // abbreviated month, no zero padding, 12-hour clock.
        use chrono::TimeZone;
        let local = chrono::Local.with_ymd_and_hms(2026, 12, 2, 22, 4, 30).unwrap();
        let s = format_long_date(local.with_timezone(&Utc));
        assert_eq!(s, "Dec 2, 2026 at 10:04 PM");
        let local = chrono::Local.with_ymd_and_hms(2026, 3, 9, 0, 5, 0).unwrap();
        let s = format_long_date(local.with_timezone(&Utc));
        assert_eq!(s, "Mar 9, 2026 at 12:05 AM");
    }

    #[test]
    fn read_time_uses_spaced_and_non_spaced_scripts() {
        // 200 spaced words = one minute, 300 non-spaced characters = one minute.
        assert_eq!(markdown::read_time_seconds(&"word ".repeat(200)), 60);
        assert_eq!(markdown::read_time_seconds(&"一".repeat(300)), 60);
        let mixed = format!("{}{}", "word ".repeat(100), "一".repeat(150));
        assert_eq!(markdown::read_time_seconds(&mixed), 60);
        assert_eq!(markdown::read_time_label(4980), "1h 23m Read Time");
        assert_eq!(markdown::read_time_label(125), "2m 5s Read Time");
        assert_eq!(markdown::read_time_label(45), "45s Read Time");
    }

    #[test]
    fn excerpt_is_the_first_prose_block_without_markup() {
        let n = Note::from_seed(
            "preview",
            "# Title\n\n**Bold** words and #tag.\n\n## Next heading\n\nMore text here.",
            0,
            0,
        );
        assert_eq!(n.excerpt(), "Bold words and");
    }

    #[test]
    fn relative_times_use_the_original_wording() {
        let now = Utc::now();
        assert_eq!(format_short_date(now), "Just now");
        assert_eq!(
            format_short_date(now - chrono::Duration::minutes(5)),
            "5 minutes ago"
        );
        assert_eq!(
            format_short_date(now - chrono::Duration::hours(2)),
            "2 hours ago"
        );
        assert_eq!(
            format_short_date(now - chrono::Duration::seconds(60 * 60 + 30)),
            "An hour ago"
        );
    }

    #[test]
    fn password_strength_follows_the_original_labels() {
        // The original scores with a bundled zxcvbn and labels scores 0–1
        // "Weak", 2 "So-so", 3 "Fair", 4 "Strong"; an empty password gets no
        // label at all, and there is no minimum length.
        assert_eq!(password_strength(""), (0, ""));
        assert_eq!(password_strength("a"), (0, "Weak"));
        assert_eq!(password_strength("password"), (0, "Weak"));
        assert_eq!(password_strength("Qwerty123"), (0, "Weak"));
        assert_eq!(password_strength("aaaa"), (0, "Weak"));
        assert_eq!(password_strength("abcabcabc"), (0, "Weak"));
        assert_eq!(password_strength("Tr0ub4dor"), (4, "Strong"));
        assert_eq!(password_strength("dG3!x"), (3, "Fair"));
        let (score, label) = password_strength("correct horse battery staple");
        assert_eq!((score, label), (4, "Strong"));
    }
}
