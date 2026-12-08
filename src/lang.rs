use std::env;

/// Minimal i18n: every user-facing string has an English and a Chinese form.
///
/// Selection order: `GIT_DISCUSS_LANG=en|zh` > `LC_ALL`/`LANG`/`LC_MESSAGES` starting with `zh` > English.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lang {
    pub zh: bool,
}

impl Lang {
    pub fn detect() -> Lang {
        if let Ok(v) = env::var("GIT_DISCUSS_LANG") {
            let v = v.to_ascii_lowercase();
            if v.starts_with("zh") {
                return Lang { zh: true };
            }
            if v.starts_with("en") {
                return Lang { zh: false };
            }
        }
        for key in ["LC_ALL", "LANG", "LC_MESSAGES"] {
            if let Ok(v) = env::var(key) {
                let v = v.to_ascii_lowercase();
                if v.starts_with("zh") {
                    return Lang { zh: true };
                }
                if v.starts_with("en") || v == "c" || v == "posix" {
                    return Lang { zh: false };
                }
            }
        }
        Lang { zh: false }
    }

    /// Pick the string for the active language.
    pub fn t<'a>(&self, en: &'a str, zh: &'a str) -> &'a str {
        if self.zh {
            zh
        } else {
            en
        }
    }
}
