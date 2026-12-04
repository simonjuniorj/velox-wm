use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    process::{Command, Stdio},
    sync::OnceLock,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XkbVariantInfo {
    pub code: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XkbLayoutInfo {
    pub code: String,
    pub description: String,
    pub variants: Vec<XkbVariantInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XkbOptionInfo {
    pub code: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct XkbCatalog {
    pub layouts: Vec<XkbLayoutInfo>,
    pub models: Vec<(String, String)>,
    pub group_options: Vec<XkbOptionInfo>,
}

static SYSTEM_XKB_CATALOG: OnceLock<XkbCatalog> = OnceLock::new();

/// Returns a cached reference to the dynamically discovered system XKB catalog.
pub fn system_xkb_catalog() -> &'static XkbCatalog {
    SYSTEM_XKB_CATALOG.get_or_init(load_system_xkb_catalog)
}

/// Dynamically loads all available XKB keyboard layouts, variants, models, and switching
/// options from the OS (`/usr/share/X11/xkb/rules/evdev.lst`, `base.lst`, or `evdev.xml`),
/// falling back to a comprehensive built-in catalog if system XKB files are missing.
pub fn load_system_xkb_catalog() -> XkbCatalog {
    let lst_candidates = [
        "/usr/share/X11/xkb/rules/evdev.lst",
        "/usr/share/X11/xkb/rules/base.lst",
        "/usr/local/share/X11/xkb/rules/evdev.lst",
    ];
    for path in lst_candidates {
        if let Ok(raw) = fs::read_to_string(path) {
            let cat = parse_xkb_lst(&raw);
            if !cat.layouts.is_empty() {
                return cat;
            }
        }
    }

    let xml_candidates = [
        "/usr/share/X11/xkb/rules/evdev.xml",
        "/usr/share/X11/xkb/rules/base.xml",
    ];
    for path in xml_candidates {
        if let Ok(raw) = fs::read_to_string(path) {
            let cat = parse_xkb_xml(&raw);
            if !cat.layouts.is_empty() {
                return cat;
            }
        }
    }

    builtin_fallback_catalog()
}

fn default_variant_for_layout(code: &str) -> XkbVariantInfo {
    let desc = if code == "pl" {
        "Polski (programisty — domyślny)".to_string()
    } else {
        "Domyślny (Standard)".to_string()
    };
    XkbVariantInfo {
        code: String::new(),
        description: desc,
    }
}

fn decorate_layout_description(code: &str, raw_desc: &str) -> String {
    if code == "pl" && !raw_desc.to_ascii_lowercase().contains("polski") {
        format!("{raw_desc} — Polski (programisty)")
    } else {
        raw_desc.to_string()
    }
}

pub fn parse_xkb_lst(raw: &str) -> XkbCatalog {
    #[derive(Copy, Clone, PartialEq, Eq)]
    enum Section {
        None,
        Model,
        Layout,
        Variant,
        Option,
    }

    let mut section = Section::None;
    let mut models = Vec::new();
    let mut layouts: Vec<XkbLayoutInfo> = Vec::new();
    let mut layout_idx_by_code: BTreeMap<String, usize> = BTreeMap::new();
    let mut group_options = default_group_options();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if let Some(sec_name) = trimmed.strip_prefix('!') {
            section = match sec_name.trim() {
                "model" => Section::Model,
                "layout" => Section::Layout,
                "variant" => Section::Variant,
                "option" => Section::Option,
                _ => Section::None,
            };
            continue;
        }

        match section {
            Section::Model => {
                if let Some((code, desc)) = split_first_whitespace(trimmed) {
                    models.push((code.to_string(), desc.to_string()));
                }
            }
            Section::Layout => {
                if let Some((code, desc)) = split_first_whitespace(trimmed) {
                    if !layout_idx_by_code.contains_key(code) {
                        let idx = layouts.len();
                        layout_idx_by_code.insert(code.to_string(), idx);
                        layouts.push(XkbLayoutInfo {
                            code: code.to_string(),
                            description: decorate_layout_description(code, desc),
                            variants: vec![default_variant_for_layout(code)],
                        });
                    }
                }
            }
            Section::Variant => {
                // Format: `<variant_code>   <layout_code>: <description>`
                if let Some((var_code, rest)) = split_first_whitespace(trimmed) {
                    if let Some((layout_code, var_desc)) = rest.split_once(':') {
                        let lcode = layout_code.trim();
                        let vdesc = var_desc.trim();
                        if let Some(&idx) = layout_idx_by_code.get(lcode) {
                            let existing = &mut layouts[idx].variants;
                            if !existing.iter().any(|v| v.code == var_code) {
                                existing.push(XkbVariantInfo {
                                    code: var_code.to_string(),
                                    description: vdesc.to_string(),
                                });
                            }
                        }
                    }
                }
            }
            Section::Option => {
                if let Some((opt_code, desc)) = split_first_whitespace(trimmed) {
                    if opt_code.starts_with("grp:")
                        || opt_code.starts_with("lv3:")
                        || opt_code.starts_with("caps:")
                    {
                        if !group_options.iter().any(|o| o.code == opt_code) {
                            group_options.push(XkbOptionInfo {
                                code: opt_code.to_string(),
                                description: desc.to_string(),
                            });
                        }
                    }
                }
            }
            Section::None => {}
        }
    }

    sort_layouts_prioritizing_polish_and_english(&mut layouts);
    if models.is_empty() {
        models.push(("pc105".to_string(), "Generic 105-key PC".to_string()));
    }

    XkbCatalog {
        layouts,
        models,
        group_options,
    }
}

pub fn parse_xkb_xml(raw: &str) -> XkbCatalog {
    let mut layouts: Vec<XkbLayoutInfo> = Vec::new();
    let mut in_layout = false;
    let mut in_variant = false;
    let mut in_config_item = false;
    let mut cur_name = String::new();
    let mut cur_desc = String::new();
    let mut current_layout: Option<XkbLayoutInfo> = None;

    for line in raw.lines() {
        let t = line.trim();
        if t == "<layout>" {
            in_layout = true;
            in_variant = false;
            current_layout = None;
        } else if t == "</layout>" {
            if let Some(l) = current_layout.take() {
                if !layouts.iter().any(|x| x.code == l.code) {
                    layouts.push(l);
                }
            }
            in_layout = false;
        } else if in_layout && t == "<variant>" {
            in_variant = true;
        } else if in_layout && t == "</variant>" {
            in_variant = false;
        } else if in_layout && t == "<configItem>" {
            in_config_item = true;
            cur_name.clear();
            cur_desc.clear();
        } else if in_layout && t == "</configItem>" {
            in_config_item = false;
            if !cur_name.is_empty() {
                let desc = if cur_desc.is_empty() {
                    cur_name.clone()
                } else {
                    cur_desc.clone()
                };
                if in_variant {
                    if let Some(ref mut l) = current_layout {
                        if !l.variants.iter().any(|v| v.code == cur_name) {
                            l.variants.push(XkbVariantInfo {
                                code: cur_name.clone(),
                                description: desc,
                            });
                        }
                    }
                } else {
                    current_layout = Some(XkbLayoutInfo {
                        code: cur_name.clone(),
                        description: decorate_layout_description(&cur_name, &desc),
                        variants: vec![default_variant_for_layout(&cur_name)],
                    });
                }
            }
        } else if in_config_item {
            if let Some(val) = extract_xml_tag(t, "name") {
                cur_name = val.to_string();
            } else if let Some(val) = extract_xml_tag(t, "description") {
                cur_desc = val.to_string();
            }
        }
    }

    sort_layouts_prioritizing_polish_and_english(&mut layouts);

    XkbCatalog {
        layouts,
        models: vec![
            ("pc105".to_string(), "Generic 105-key PC".to_string()),
            ("pc104".to_string(), "Generic 104-key PC".to_string()),
        ],
        group_options: default_group_options(),
    }
}

fn extract_xml_tag<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let rest = line.strip_prefix(&open)?;
    rest.strip_suffix(&close)
}

fn split_first_whitespace(s: &str) -> Option<(&str, &str)> {
    let idx = s.find(char::is_whitespace)?;
    let first = &s[..idx];
    let rest = s[idx..].trim();
    if first.is_empty() || rest.is_empty() {
        None
    } else {
        Some((first, rest))
    }
}

fn sort_layouts_prioritizing_polish_and_english(layouts: &mut [XkbLayoutInfo]) {
    layouts.sort_by(|a, b| {
        let rank = |code: &str| match code {
            "pl" => 0,
            "us" => 1,
            "gb" => 2,
            "de" => 3,
            "ua" => 4,
            "cz" => 5,
            "sk" => 6,
            "fr" => 7,
            "es" => 8,
            "it" => 9,
            _ => 10,
        };
        rank(&a.code)
            .cmp(&rank(&b.code))
            .then_with(|| a.description.cmp(&b.description))
    });
}

fn default_group_options() -> Vec<XkbOptionInfo> {
    vec![
        XkbOptionInfo {
            code: String::new(),
            description: "Brak dodatkowej opcji XKB (tylko skrót WM Win+Space)".to_string(),
        },
        XkbOptionInfo {
            code: "grp:alt_shift_toggle".to_string(),
            description: "Alt + Shift przełącza układ klawiatury".to_string(),
        },
        XkbOptionInfo {
            code: "grp:win_space_toggle".to_string(),
            description: "Win + Space przełącza układ klawiatury".to_string(),
        },
        XkbOptionInfo {
            code: "grp:ctrl_shift_toggle".to_string(),
            description: "Ctrl + Shift przełącza układ klawiatury".to_string(),
        },
        XkbOptionInfo {
            code: "grp:caps_toggle".to_string(),
            description: "Caps Lock przełącza układ klawiatury".to_string(),
        },
        XkbOptionInfo {
            code: "lv3:ralt_switch".to_string(),
            description: "Prawy Alt (AltGr) jako klawisz 3. poziomu (polskie znaki)".to_string(),
        },
    ]
}

fn builtin_fallback_catalog() -> XkbCatalog {
    let entries: &[(&str, &str, &[(&str, &str)])] = &[
        (
            "pl",
            "Polish — Polski (programisty)",
            &[
                ("legacy", "Polish (legacy / maszynowy)"),
                ("qwertz", "Polish (QWERTZ)"),
                ("dvorak", "Polish (Dvorak)"),
                ("dvorak_quotes", "Polish (Dvorak, with Polish quotes)"),
                ("colemak", "Polish (Colemak)"),
                ("colemak_dh", "Polish (Colemak-DH)"),
                ("csb", "Kashubian (Kaszubski)"),
                ("szl", "Silesian (Śląski)"),
            ],
        ),
        (
            "us",
            "English (US)",
            &[
                ("intl", "English (US, intl., with dead keys)"),
                ("altgr-intl", "English (US, intl., AltGr dead keys)"),
                ("dvorak", "English (Dvorak)"),
                ("colemak", "English (Colemak)"),
                ("colemak_dh", "English (Colemak-DH)"),
            ],
        ),
        (
            "gb",
            "English (UK)",
            &[("extd", "English (UK, extended, Windows)"), ("intl", "English (UK, intl.)")],
        ),
        (
            "de",
            "German",
            &[("nodeadkeys", "German (no dead keys)"), ("qwerty", "German (QWERTY)")],
        ),
        ("ua", "Ukrainian", &[("winkeys", "Ukrainian (Windows)")]),
        ("cz", "Czech", &[("qwerty", "Czech (QWERTY)")]),
        ("sk", "Slovak", &[("qwerty", "Slovak (QWERTY)")]),
        ("fr", "French", &[("nodeadkeys", "French (no dead keys)")]),
        ("es", "Spanish", &[("nodeadkeys", "Spanish (no dead keys)")]),
        ("it", "Italian", &[("nodeadkeys", "Italian (no dead keys)")]),
        ("pt", "Portuguese", &[]),
        ("br", "Portuguese (Brazil)", &[]),
        ("nl", "Dutch", &[]),
        ("se", "Swedish", &[]),
        ("no", "Norwegian", &[]),
        ("dk", "Danish", &[]),
        ("fi", "Finnish", &[]),
        ("hu", "Hungarian", &[]),
        ("ro", "Romanian", &[]),
        ("ru", "Russian", &[]),
        ("tr", "Turkish", &[]),
        ("jp", "Japanese", &[]),
        ("kr", "Korean", &[]),
    ];

    let mut layouts = Vec::with_capacity(entries.len());
    for (code, desc, vars) in entries {
        let mut variants = vec![default_variant_for_layout(code)];
        for (vc, vd) in *vars {
            variants.push(XkbVariantInfo {
                code: (*vc).to_string(),
                description: (*vd).to_string(),
            });
        }
        layouts.push(XkbLayoutInfo {
            code: (*code).to_string(),
            description: (*desc).to_string(),
            variants,
        });
    }

    XkbCatalog {
        layouts,
        models: vec![
            ("pc105".to_string(), "Generic 105-key PC".to_string()),
            ("pc104".to_string(), "Generic 104-key PC".to_string()),
        ],
        group_options: default_group_options(),
    }
}

/// Detects the default keyboard layout from environment or system config files,
/// defaulting to `"pl"` (Polski programisty) as the standard fallback.
pub fn detect_default_system_layout() -> String {
    if let Ok(env_layout) = std::env::var("XKB_DEFAULT_LAYOUT") {
        let first = env_layout.split(',').next().unwrap_or("").trim();
        if !first.is_empty() {
            return first.to_string();
        }
    }
    if let Ok(raw) = fs::read_to_string("/etc/default/keyboard") {
        for line in raw.lines() {
            if let Some(val) = line.trim().strip_prefix("XKBLAYOUT=") {
                let clean = val.trim_matches('"').trim_matches('\'');
                let first = clean.split(',').next().unwrap_or("").trim();
                if !first.is_empty() {
                    return first.to_string();
                }
            }
        }
    }
    if let Ok(raw) = fs::read_to_string("/etc/vconsole.conf") {
        for line in raw.lines() {
            if let Some(val) = line.trim().strip_prefix("KEYMAP=") {
                let clean = val.trim_matches('"').trim_matches('\'');
                let first = clean.split('-').next().unwrap_or("").trim();
                if !first.is_empty() && first.len() <= 4 {
                    return first.to_string();
                }
            }
        }
    }
    "pl".to_string()
}

/// Returns human-friendly name for a layout code (e.g. `"pl"` -> `"Polish — Polski (programisty)"`).
pub fn layout_display_name(code: &str) -> String {
    let trimmed = code.trim();
    if let Some(info) = system_xkb_catalog()
        .layouts
        .iter()
        .find(|l| l.code.eq_ignore_ascii_case(trimmed))
    {
        return format!("{} ({})", info.description, info.code);
    }
    trimmed.to_uppercase()
}

/// Synchronizes XWayland / X11 keyboard layout using `setxkbmap` if available.
pub fn sync_xwayland_keymap(
    x11_display: Option<&str>,
    model: &str,
    layouts_csv: &str,
    variants_csv: &str,
    options: &str,
) {
    let Some(disp) = x11_display.filter(|s| !s.is_empty()) else {
        return;
    };
    if !Path::new("/usr/bin/setxkbmap").exists() && !Path::new("/bin/setxkbmap").exists() {
        return;
    }
    let disp = disp.to_string();
    let model = if model.trim().is_empty() {
        "pc105".to_string()
    } else {
        model.trim().to_string()
    };
    let layouts = if layouts_csv.trim().is_empty() {
        "pl".to_string()
    } else {
        layouts_csv.trim().to_string()
    };
    let variants = variants_csv.trim().to_string();
    let options = options.trim().to_string();

    std::thread::spawn(move || {
        let mut cmd = Command::new("setxkbmap");
        cmd.arg("-display")
            .arg(&disp)
            .arg("-model")
            .arg(&model)
            .arg("-layout")
            .arg(&layouts);
        if !variants.is_empty() {
            cmd.arg("-variant").arg(&variants);
        }
        // Reset previous options first so removed options don't linger
        cmd.arg("-option");
        if !options.is_empty() {
            for opt in options.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                cmd.arg("-option").arg(opt);
            }
        }
        let _ = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

/// Maps `AltGr + <base_key>` for the Polish programmer's layout (`pl`) when fallback
/// composition is requested.
pub fn polish_programmer_altgr_char(base_ascii: char, shift: bool) -> Option<char> {
    let lower = base_ascii.to_ascii_lowercase();
    let mapped = match lower {
        'a' => ('ą', 'Ą'),
        'c' => ('ć', 'Ć'),
        'e' => ('ę', 'Ę'),
        'l' => ('ł', 'Ł'),
        'n' => ('ń', 'Ń'),
        'o' => ('ó', 'Ó'),
        's' => ('ś', 'Ś'),
        'x' => ('ź', 'Ź'),
        'z' => ('ż', 'Ż'),
        'u' => ('€', '€'),
        _ => return None,
    };
    Some(if shift || base_ascii.is_ascii_uppercase() {
        mapped.1
    } else {
        mapped.0
    })
}

/// Checks whether a keysym or character belongs to Level-3 / diacritic output (such as
/// Polish `ą, ć, ę, ł, ń, ó, ś, ź, ż, Ą, Ć, Ę, Ł, Ń, Ó, Ś, Ź, Ż` or non-ASCII symbols)
/// so the window manager never intercepts it as an `Alt+<key>` shortcut.
pub fn is_non_ascii_or_diacritic_sym(sym_char: Option<char>, utf8: Option<&str>) -> bool {
    if let Some(ch) = sym_char {
        if !ch.is_ascii() && !ch.is_control() {
            return true;
        }
    }
    if let Some(s) = utf8 {
        if s.chars().any(|c| !c.is_ascii() && !c.is_control()) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_system_or_fallback_xkb_catalog_with_polish() {
        let catalog = load_system_xkb_catalog();
        assert!(
            catalog.layouts.len() >= 15,
            "Expected comprehensive layout catalog, got {}",
            catalog.layouts.len()
        );
        let pl = catalog
            .layouts
            .iter()
            .find(|l| l.code == "pl")
            .expect("Polish layout 'pl' must exist");
        assert!(pl.description.contains("Pol"));
        assert!(!pl.variants.is_empty());
        assert_eq!(pl.variants[0].code, "");
        assert!(pl.variants[0].description.contains("Polski"));
    }

    #[test]
    fn parses_evdev_lst_format_correctly() {
        let sample = r#"
! model
  pc105           Generic 105-key PC

! layout
  us              English (US)
  pl              Polish
  de              German

! variant
  qwertz          pl: Polish (QWERTZ)
  dvorak          pl: Polish (Dvorak)
  nodeadkeys      de: German (no dead keys)

! option
  grp:alt_shift_toggle Alt+Shift
"#;
        let cat = parse_xkb_lst(sample);
        assert_eq!(cat.layouts[0].code, "pl");
        assert_eq!(cat.layouts[0].variants.len(), 3);
        assert_eq!(cat.layouts[0].variants[0].code, "");
        assert_eq!(cat.layouts[0].variants[1].code, "qwertz");
        assert_eq!(cat.layouts[0].variants[2].code, "dvorak");
    }

    #[test]
    fn polish_diacritics_mapping_complete() {
        let pairs = [
            ('a', 'ą', 'Ą'),
            ('c', 'ć', 'Ć'),
            ('e', 'ę', 'Ę'),
            ('l', 'ł', 'Ł'),
            ('n', 'ń', 'Ń'),
            ('o', 'ó', 'Ó'),
            ('s', 'ś', 'Ś'),
            ('x', 'ź', 'Ź'),
            ('z', 'ż', 'Ż'),
        ];
        for (base, lower, upper) in pairs {
            assert_eq!(polish_programmer_altgr_char(base, false), Some(lower));
            assert_eq!(polish_programmer_altgr_char(base, true), Some(upper));
            assert!(is_non_ascii_or_diacritic_sym(Some(lower), None));
            assert!(is_non_ascii_or_diacritic_sym(Some(upper), None));
        }
    }
}
