use std::borrow::Cow;

use eframe::egui::{self, Color32, FontFamily, FontId, TextStyle, Visuals};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Palette {
    pub name: Cow<'static, str>,
    pub heading_color: Option<Color32>,
    pub dark: bool,
    pub bg: Color32,
    pub bg_secondary: Color32,
    pub bg_tertiary: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub accent: Color32,
    pub selection: Color32,
    pub sidebar_bg: Color32,
    pub sidebar_bg2: Color32,
    pub sidebar_text: Color32,
    pub sidebar_text2: Color32,
    pub sidebar_icon: Color32,
    pub sidebar_selected: Color32,
    pub notes_bg: Color32,
    pub notes_selected: Color32,
    pub toolbar_bg: Color32,
    pub border: Color32,
    pub link: Color32,
    pub code_bg: Color32,
    pub highlight: Color32,
    pub highlight_text: Color32,
}

impl Palette {
    /// Inline code is not ordinary prose: a warm amber marks it without
    /// competing with links or the accent colour.
    pub fn code_text(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0xE9, 0xA0, 0x4C)
        } else {
            Color32::from_rgb(0x8D, 0x4B, 0x0C)
        }
    }

    pub fn heading(&self) -> Color32 {
        self.heading_color.unwrap_or(self.text)
    }

    pub fn accent_text(&self) -> Color32 {
        if contrast(self.bg, self.accent) >= 4.5 {
            self.bg
        } else {
            readable_text(self.accent)
        }
    }

    pub fn derive_colors(&mut self, before: &Self) {
        if self.bg != before.bg || self.text != before.text {
            self.bg_secondary = tint(self.bg, self.text, 6);
            self.bg_tertiary = tint(self.bg, self.text, 12);
            self.border = tint(self.bg, self.text, 19);
            self.code_bg = self.bg_secondary;
            self.toolbar_bg = self.bg;
            self.notes_bg = self.bg;
        }
        if self.bg != before.bg || self.text_secondary != before.text_secondary {
            self.text_tertiary = tint(self.text_secondary, self.bg, 10);
        }
        if self.text != before.text {
            self.heading_color = None;
        }
        if self.bg != before.bg || self.accent != before.accent {
            self.selection = tint(self.bg, self.accent, 24);
            self.notes_selected = tint(self.notes_bg, self.accent, 14);
        }
        if self.sidebar_bg != before.sidebar_bg || self.sidebar_text != before.sidebar_text {
            self.sidebar_bg2 = tint(self.sidebar_bg, self.sidebar_text, 12);
            self.sidebar_text2 = self.sidebar_text;
            self.sidebar_icon = tint(self.sidebar_text, self.sidebar_bg, 14);
        }
        if self.sidebar_bg != before.sidebar_bg || self.accent != before.accent {
            self.sidebar_selected = tint(self.sidebar_bg, self.accent, 23);
        }
        if self.highlight != before.highlight {
            self.highlight_text = readable_text(self.highlight);
        }
    }

    pub fn set_appearance(&mut self, dark: bool) {
        if self.dark == dark {
            return;
        }
        self.dark = dark;
        if (luminance(self.bg) < 0.35) == dark {
            return;
        }

        let before = self.clone();
        let paper = by_name(if dark { "Moss Dark" } else { "Moss" });
        self.bg = tint(paper.bg, self.bg, 7);
        self.text = tint(paper.text, self.text, 7);
        self.text_secondary = tint(paper.text_secondary, self.text_secondary, 7);
        self.accent = contrasting_color(self.accent, self.bg, 3.0);
        self.link = contrasting_color(self.link, self.bg, 4.5);
        self.derive_colors(&before);
    }

    pub fn low_contrast_roles(&self) -> impl Iterator<Item = &'static str> + '_ {
        [
            ("Text on paper", self.text, self.bg),
            ("Secondary text", self.text_secondary, self.notes_selected),
            ("Selected text", self.text, self.selection),
            ("Sidebar text", self.sidebar_text, self.sidebar_bg),
            ("Selected sidebar text", self.sidebar_text2, self.sidebar_selected),
            ("Links", self.link, self.bg),
            ("Highlight text", self.highlight_text, self.highlight),
        ].into_iter().filter_map(|(label, fg, bg)| (contrast(fg, bg) < 4.5).then_some(label))
            .chain((contrast(self.sidebar_icon, self.sidebar_bg) < 3.0
                || contrast(self.sidebar_icon, self.sidebar_selected) < 3.0).then_some("Sidebar icons"))
    }
}

pub(crate) fn tint(surface: Color32, color: Color32, percent: u16) -> Color32 {
    let mix = |a: u8, b: u8| ((u16::from(a) * (100 - percent) + u16::from(b) * percent + 50) / 100) as u8;
    c(mix(surface.r(), color.r()), mix(surface.g(), color.g()), mix(surface.b(), color.b()))
}

pub(crate) fn readable_text(background: Color32) -> Color32 {
    if contrast(Color32::WHITE, background) > contrast(Color32::BLACK, background) {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn contrasting_color(color: Color32, background: Color32, minimum: f64) -> Color32 {
    let target = readable_text(background);
    (0..=100).map(|percent| tint(color, target, percent))
        .find(|color| contrast(*color, background) >= minimum)
        .unwrap_or(target)
}

const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const THEMES: &[Palette] = &[
    Palette {
        name: Cow::Borrowed("Moss"),
        heading_color: None,
        dark: false,
        bg: c(0xFA, 0xF9, 0xF4),
        bg_secondary: c(0xF0, 0xF1, 0xE9),
        bg_tertiary: c(0xE5, 0xE8, 0xDE),
        text: c(0x30, 0x35, 0x2C),
        text_secondary: c(0x5C, 0x62, 0x58),
        text_tertiary: c(0x62, 0x69, 0x5E),
        accent: c(0x2F, 0x72, 0x46),
        selection: c(0xD5, 0xE6, 0xCF),
        sidebar_bg: c(0x2D, 0x34, 0x2F),
        sidebar_bg2: c(0x41, 0x4B, 0x42),
        sidebar_text: c(0xD3, 0xDA, 0xD0),
        sidebar_text2: c(0xFF, 0xFF, 0xFF),
        sidebar_icon: c(0xA7, 0xB2, 0xA4),
        sidebar_selected: c(0x3D, 0x51, 0x42),
        notes_bg: c(0xFA, 0xF9, 0xF4),
        notes_selected: c(0xE1, 0xEB, 0xDD),
        toolbar_bg: c(0xFA, 0xF9, 0xF4),
        border: c(0xE3, 0xE7, 0xDC),
        link: c(0x25, 0x68, 0x43),
        code_bg: c(0xF0, 0xF1, 0xE9),
        highlight: c(0xD9, 0xEC, 0xAF),
        highlight_text: c(0x26, 0x36, 0x15),
    },
    Palette {
        name: Cow::Borrowed("Moss Dark"),
        heading_color: Some(c(0xD6, 0xE4, 0xD1)),
        dark: true,
        bg: c(0x20, 0x25, 0x1F),
        bg_secondary: c(0x2B, 0x33, 0x29),
        bg_tertiary: c(0x3D, 0x48, 0x3A),
        text: c(0xDE, 0xE4, 0xDA),
        text_secondary: c(0xB8, 0xC2, 0xB3),
        text_tertiary: c(0xAF, 0xB9, 0xAA),
        accent: c(0xA5, 0xC7, 0x78),
        selection: c(0x3A, 0x4B, 0x34),
        sidebar_bg: c(0x28, 0x2F, 0x26),
        sidebar_bg2: c(0x3D, 0x49, 0x39),
        sidebar_text: c(0xC6, 0xCF, 0xC1),
        sidebar_text2: c(0xE0, 0xE7, 0xDB),
        sidebar_icon: c(0xBC, 0xC8, 0xB7),
        sidebar_selected: c(0x3B, 0x4D, 0x32),
        notes_bg: c(0x20, 0x25, 0x1F),
        notes_selected: c(0x30, 0x3E, 0x2C),
        toolbar_bg: c(0x20, 0x25, 0x1F),
        border: c(0x3C, 0x47, 0x39),
        link: c(0xB4, 0xD8, 0x95),
        code_bg: c(0x2B, 0x33, 0x29),
        highlight: c(0x4A, 0x60, 0x38),
        highlight_text: c(0xE7, 0xF6, 0xD8),
    },
    Palette {
        name: Cow::Borrowed("Slate Blue"),
        heading_color: None,
        dark: false,
        bg: c(0xFF, 0xFF, 0xFF),
        bg_secondary: c(0xF3, 0xF5, 0xF7),
        bg_tertiary: c(0xE4, 0xE5, 0xE6),
        text: c(0x36, 0x36, 0x36),
        text_secondary: c(0x60, 0x60, 0x60),
        text_tertiary: c(0x64, 0x64, 0x64),
        accent: c(0x11, 0x58, 0xA7),
        selection: c(0xD3, 0xE6, 0xFB),
        sidebar_bg: c(0x2E, 0x32, 0x35),
        sidebar_bg2: c(0x47, 0x47, 0x47),
        sidebar_text: c(0xD1, 0xD1, 0xD1),
        sidebar_text2: c(0xFF, 0xFF, 0xFF),
        sidebar_icon: c(0x9F, 0xA0, 0x9F),
        sidebar_selected: c(0x3E, 0x43, 0x47),
        notes_bg: c(0xFF, 0xFF, 0xFF),
        notes_selected: c(0xF3, 0xF5, 0xF7),
        toolbar_bg: c(0xFF, 0xFF, 0xFF),
        border: c(0xE4, 0xE5, 0xE6),
        link: c(0x11, 0x58, 0xA7),
        code_bg: c(0xF3, 0xF5, 0xF7),
        highlight: c(0xD3, 0xFF, 0xA4),
        highlight_text: c(0x1A, 0x32, 0x00),
    },
    Palette {
        name: Cow::Borrowed("Solarized Light"),
        heading_color: None,
        dark: false,
        bg: c(0xFD, 0xF6, 0xE3),
        bg_secondary: c(0xF3, 0xEB, 0xD5),
        bg_tertiary: c(0xE8, 0xDD, 0xC3),
        text: c(0x24, 0x43, 0x4D),
        text_secondary: c(0x48, 0x5A, 0x59),
        text_tertiary: c(0x4E, 0x60, 0x5F),
        accent: c(0x14, 0x61, 0x8A),
        selection: c(0xDF, 0xE5, 0xCD),
        sidebar_bg: c(0xED, 0xE4, 0xCD),
        sidebar_bg2: c(0xE2, 0xD6, 0xBA),
        sidebar_text: c(0x3B, 0x51, 0x4F),
        sidebar_text2: c(0x20, 0x3B, 0x42),
        sidebar_icon: c(0x41, 0x62, 0x60),
        sidebar_selected: c(0xDC, 0xE3, 0xCA),
        notes_bg: c(0xF8, 0xF0, 0xD8),
        notes_selected: c(0xE4, 0xE7, 0xCF),
        toolbar_bg: c(0xFD, 0xF6, 0xE3),
        border: c(0xD7, 0xCA, 0xAC),
        link: c(0x14, 0x5F, 0x88),
        code_bg: c(0xF3, 0xEB, 0xD5),
        highlight: c(0xF5, 0xE0, 0xA2),
        highlight_text: c(0x46, 0x3A, 0x14),
    },
    Palette {
        name: Cow::Borrowed("Catppuccin Latte"),
        heading_color: None,
        dark: false,
        bg: c(0xEF, 0xF1, 0xF5),
        bg_secondary: c(0xE6, 0xE9, 0xEF),
        bg_tertiary: c(0xDC, 0xE0, 0xE8),
        text: c(0x34, 0x37, 0x4B),
        text_secondary: c(0x4B, 0x50, 0x68),
        text_tertiary: c(0x51, 0x56, 0x6F),
        accent: c(0x6C, 0x34, 0x8E),
        selection: c(0xDD, 0xD4, 0xEE),
        sidebar_bg: c(0xDC, 0xE0, 0xE8),
        sidebar_bg2: c(0xD2, 0xD7, 0xE2),
        sidebar_text: c(0x45, 0x49, 0x62),
        sidebar_text2: c(0x31, 0x22, 0x44),
        sidebar_icon: c(0x53, 0x57, 0x78),
        sidebar_selected: c(0xD7, 0xCA, 0xE9),
        notes_bg: c(0xE6, 0xE9, 0xEF),
        notes_selected: c(0xDF, 0xD5, 0xEE),
        toolbar_bg: c(0xEF, 0xF1, 0xF5),
        border: c(0xC6, 0xCB, 0xE0),
        link: c(0x5D, 0x32, 0x86),
        code_bg: c(0xE6, 0xE9, 0xEF),
        highlight: c(0xF3, 0xDF, 0xAD),
        highlight_text: c(0x4B, 0x36, 0x12),
    },
    Palette {
        name: Cow::Borrowed("One Dark"),
        heading_color: None,
        dark: true,
        bg: c(0x28, 0x2C, 0x34),
        bg_secondary: c(0x30, 0x36, 0x40),
        bg_tertiary: c(0x3B, 0x43, 0x50),
        text: c(0xE5, 0xE9, 0xF0),
        text_secondary: c(0xC0, 0xC9, 0xD7),
        text_tertiary: c(0xAE, 0xBA, 0xCD),
        accent: c(0x76, 0xBB, 0xF2),
        selection: c(0x3D, 0x50, 0x67),
        sidebar_bg: c(0x21, 0x25, 0x2B),
        sidebar_bg2: c(0x2F, 0x37, 0x42),
        sidebar_text: c(0xC3, 0xCC, 0xDA),
        sidebar_text2: c(0xF0, 0xF6, 0xFF),
        sidebar_icon: c(0xA6, 0xB8, 0xCD),
        sidebar_selected: c(0x33, 0x45, 0x5B),
        notes_bg: c(0x24, 0x28, 0x31),
        notes_selected: c(0x35, 0x42, 0x55),
        toolbar_bg: c(0x28, 0x2C, 0x34),
        border: c(0x40, 0x49, 0x57),
        link: c(0x88, 0xC7, 0xF8),
        code_bg: c(0x30, 0x36, 0x40),
        highlight: c(0x58, 0x4B, 0x32),
        highlight_text: c(0xFF, 0xEC, 0xC3),
    },
    Palette {
        name: Cow::Borrowed("Dracula"),
        heading_color: None,
        dark: true,
        bg: c(0x28, 0x2A, 0x36),
        bg_secondary: c(0x30, 0x32, 0x41),
        bg_tertiary: c(0x3A, 0x3C, 0x4F),
        text: c(0xF8, 0xF8, 0xF2),
        text_secondary: c(0xCB, 0xCD, 0xE6),
        text_tertiary: c(0xB6, 0xBA, 0xD8),
        accent: c(0xBD, 0x93, 0xF9),
        selection: c(0x44, 0x47, 0x5A),
        sidebar_bg: c(0x1F, 0x20, 0x2A),
        sidebar_bg2: c(0x30, 0x31, 0x41),
        sidebar_text: c(0xD1, 0xD1, 0xEA),
        sidebar_text2: c(0xFA, 0xED, 0xFF),
        sidebar_icon: c(0xB5, 0xA7, 0xDA),
        sidebar_selected: c(0x3C, 0x34, 0x55),
        notes_bg: c(0x24, 0x25, 0x30),
        notes_selected: c(0x38, 0x32, 0x4B),
        toolbar_bg: c(0x28, 0x2A, 0x36),
        border: c(0x49, 0x4A, 0x61),
        link: c(0x8B, 0xE9, 0xFD),
        code_bg: c(0x30, 0x32, 0x41),
        highlight: c(0x54, 0x44, 0x63),
        highlight_text: c(0xF6, 0xD6, 0xFF),
    },
    Palette {
        name: Cow::Borrowed("Synthwave 80"),
        heading_color: None,
        dark: true,
        bg: c(0x25, 0x1B, 0x37),
        bg_secondary: c(0x30, 0x22, 0x48),
        bg_tertiary: c(0x41, 0x30, 0x52),
        text: c(0xF8, 0xEE, 0xFF),
        text_secondary: c(0xDE, 0xCD, 0xEB),
        text_tertiary: c(0xC8, 0xB3, 0xDA),
        accent: c(0xFF, 0x82, 0xDC),
        selection: c(0x58, 0x3A, 0x69),
        sidebar_bg: c(0x1C, 0x14, 0x2C),
        sidebar_bg2: c(0x34, 0x23, 0x45),
        sidebar_text: c(0xE0, 0xCD, 0xF1),
        sidebar_text2: c(0xFF, 0xF1, 0xFD),
        sidebar_icon: c(0x79, 0xF5, 0xE7),
        sidebar_selected: c(0x46, 0x28, 0x50),
        notes_bg: c(0x20, 0x16, 0x2F),
        notes_selected: c(0x43, 0x29, 0x4F),
        toolbar_bg: c(0x25, 0x1B, 0x37),
        border: c(0x55, 0x42, 0x68),
        link: c(0x7E, 0xF8, 0xE6),
        code_bg: c(0x30, 0x22, 0x48),
        highlight: c(0x5C, 0x3C, 0x56),
        highlight_text: c(0xFF, 0xE9, 0xAD),
    },
];

pub fn by_name(name: &str) -> Palette {
    THEMES
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
        .unwrap_or(&THEMES[0])
        .clone()
}

/// Menu actions are rows, not a stack of outlined form buttons.
pub fn menu_contents(ui: &mut egui::Ui, p: &Palette) {
    menu_contents_with_width(ui, p, MENU_WIDTH);
}

pub fn menu_contents_with_width(ui: &mut egui::Ui, p: &Palette, width: f32) {
    ui.set_min_width(width);
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.spacing_mut().interact_size.y = MENU_ROW_HEIGHT;
    ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
    ui.visuals_mut().button_frame = false;
    ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;
    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    ui.visuals_mut().widgets.hovered.bg_stroke = egui::Stroke::NONE;
    ui.visuals_mut().widgets.hovered.weak_bg_fill = p.selection;
}

pub fn visuals(p: &Palette) -> Visuals {
    let mut visuals = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.panel_fill = p.bg;
    visuals.window_fill = p.bg;
    visuals.extreme_bg_color = p.bg_secondary;
    visuals.faint_bg_color = p.bg_secondary;
    visuals.code_bg_color = p.code_bg;
    visuals.override_text_color = Some(p.text);
    visuals.hyperlink_color = p.link;
    visuals.selection.bg_fill = p.selection;
    visuals.selection.stroke = egui::Stroke::new(1.0, p.accent);
    visuals.widgets.noninteractive.bg_fill = p.bg;
    visuals.widgets.noninteractive.weak_bg_fill = p.bg_secondary;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.border);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, p.text);
    visuals.widgets.inactive.weak_bg_fill = p.bg_secondary;
    visuals.widgets.inactive.bg_fill = p.bg_secondary;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, p.border);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, p.text);
    visuals.widgets.hovered.weak_bg_fill = p.bg_tertiary;
    visuals.widgets.hovered.bg_fill = p.bg_tertiary;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.border);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, p.text);
    visuals.widgets.active.weak_bg_fill = p.selection;
    visuals.widgets.active.bg_fill = p.selection;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, p.text);
    visuals.window_stroke = egui::Stroke::new(1.0, p.border);
    for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
        state.corner_radius = egui::CornerRadius::same(CONTROL_RADIUS);
    }
    visuals.window_corner_radius = egui::CornerRadius::same(8);
    visuals.menu_corner_radius = egui::CornerRadius::same(8);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: egui::Color32::from_black_alpha(50),
    };
    visuals
}

pub fn apply_context(ctx: &egui::Context, p: &Palette, _editor_font_size: f32) {
    // UI density is independent of the document's text-size preference.
    ctx.set_visuals(visuals(p));
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = FORM_SPACING;
    style.spacing.interact_size.y = 32.0;
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.menu_margin = egui::Margin::same(8);
    style.spacing.menu_width = MENU_WIDTH;
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(UI_TITLE, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(UI_BODY, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(UI_BODY, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(UI_HELP, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(UI_BODY, FontFamily::Monospace),
    );
    ctx.set_style(style);
}

// Shared typography and geometry for app controls and dialogs.
pub const UI_TITLE: f32 = 23.0;
pub const MENU_WIDTH: f32 = 240.0;
pub const MENU_ROW_HEIGHT: f32 = 32.0;
pub const UI_SECTION: f32 = 17.0;
pub const UI_BODY: f32 = 15.0;
pub const UI_HELP: f32 = 13.0;
pub const CONTROL_RADIUS: u8 = 8;
pub const FORM_SPACING: egui::Vec2 = egui::Vec2::new(12.0, 8.0);

pub fn dialog_frame(ctx: &egui::Context, palette: &Palette) -> egui::Frame {
    egui::Frame::popup(&ctx.style())
        .fill(palette.bg)
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::same(20))
}

fn luminance(color: Color32) -> f64 {
    let linear = |channel: u8| {
        let value = f64::from(channel) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}

fn contrast(a: Color32, b: Color32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_appearance_converts_main_surfaces_and_preserves_sidebar_icons() {
        let mut palette = by_name("Dracula");
        let icon = palette.sidebar_icon;
        palette.set_appearance(false);
        assert!(!palette.dark);
        for surface in [palette.bg, palette.notes_bg, palette.toolbar_bg, palette.code_bg] {
            assert!(luminance(surface) > 0.6);
            assert!(contrast(palette.text, surface) >= 4.5);
        }
        assert!(contrast(palette.link, palette.bg) >= 4.5);
        assert_eq!(palette.sidebar_icon, icon);

        palette.set_appearance(true);
        assert!(palette.dark);
        for surface in [palette.bg, palette.notes_bg, palette.toolbar_bg, palette.code_bg] {
            assert!(luminance(surface) < 0.15);
            assert!(contrast(palette.text, surface) >= 4.5);
        }
        assert_eq!(palette.sidebar_icon, icon);
    }

    #[test]
    fn text_remains_readable_in_every_palette() {
        for palette in THEMES {
            for (label, foreground, background) in [
                ("document text", palette.text, palette.bg),
                ("secondary text", palette.text_secondary, palette.bg),
                ("muted text", palette.text_tertiary, palette.bg_secondary),
                ("selected text", palette.text, palette.selection),
                ("notes preview", palette.text_secondary, palette.notes_bg),
                ("selected note preview", palette.text_secondary, palette.notes_selected),
                ("sidebar text", palette.sidebar_text, palette.sidebar_bg),
                ("selected sidebar text", palette.sidebar_text2, palette.sidebar_selected),
                ("document link", palette.link, palette.bg),
                ("inline code", palette.code_text(), palette.code_bg),
                ("highlight", palette.highlight_text, palette.highlight),
                ("accent button label", palette.bg, palette.accent),
            ] {
                let ratio = contrast(foreground, background);
                assert!(ratio >= 4.5, "{} {label} has {ratio:.2}:1 contrast", palette.name);
            }
            assert!(contrast(palette.sidebar_icon, palette.sidebar_bg) >= 3.0,
                "{} sidebar icons need sufficient contrast", palette.name);
        }
    }
}
