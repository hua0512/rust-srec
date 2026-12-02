//! Desktop shell internationalization.
//!
//! Resolves localized strings for native desktop surfaces (system tray menu,
//! tray tooltip, update/test notifications, and recording-protection dialogs)
//! from the embedded YAML catalogs under `rust-srec/src-tauri/locales/`.

// `rust_i18n::i18n!("locales", ...)` is invoked at the crate root in `lib.rs`
// because `rust_i18n::t!` resolves `_rust_i18n_t` at `crate::_rust_i18n_t`.
//
// `rust_i18n::i18n!` reads `locales/` at compile time without telling rustc,
// so a locale edit would otherwise leave stale translations in the build.
// Including each file registers it as a compile input. Every file in
// `locales/` must be listed here.
const _: &str = include_str!("../locales/en.yml");
const _: &str = include_str!("../locales/zh-CN.yml");

/// Supported desktop shell locales, matching the frontend Lingui catalogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum DesktopLocale {
    #[default]
    En = 0,
    ZhCn = 1,
}

impl DesktopLocale {
    #[cfg(test)]
    const ALL: &[Self] = &[Self::En, Self::ZhCn];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    pub(crate) const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::ZhCn,
            _ => Self::En,
        }
    }

    /// Map a BCP 47 or POSIX locale tag to a supported [`DesktopLocale`].
    ///
    /// Mirrors the frontend's `getPreferredLocale` mapping (`en*` -> `En`,
    /// `zh*` -> `ZhCn`) and strips POSIX encoding/modifier suffixes such as
    /// `zh_CN.UTF-8` or `en_US@euro`.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        let tag = trimmed.split(['@', '.']).next().unwrap_or(trimmed);
        let base = tag.split(['-', '_']).next()?;

        if base.eq_ignore_ascii_case("en") {
            Some(Self::En)
        } else if base.eq_ignore_ascii_case("zh") {
            Some(Self::ZhCn)
        } else {
            None
        }
    }
}

/// Localize a desktop shell message in an explicit [`DesktopLocale`].
macro_rules! t_str_in {
    ($locale:expr, $key:expr $(,)?) => {{
        let locale: crate::i18n::DesktopLocale = $locale;
        ::rust_i18n::t!($key, locale = locale.as_str()).into_owned()
    }};
    ($locale:expr, $key:expr, $($k:ident = $v:expr),+ $(,)?) => {{
        let locale: crate::i18n::DesktopLocale = $locale;
        ::rust_i18n::t!($key, locale = locale.as_str(), $($k = $v),+).into_owned()
    }};
}

pub(crate) use t_str_in;

fn resolve_initial_locale_from(
    saved_locale: Option<DesktopLocale>,
    env_locale: Option<&str>,
    system_locale: Option<&str>,
) -> DesktopLocale {
    saved_locale
        .or_else(|| env_locale.and_then(DesktopLocale::parse))
        .or_else(|| system_locale.and_then(DesktopLocale::parse))
        .unwrap_or_default()
}

/// Pick the desktop shell's startup locale from saved settings, `RUST_SREC_LOCALE`,
/// the OS locale, and finally [`DesktopLocale::default`].
pub fn resolve_initial_locale(saved_locale: Option<DesktopLocale>) -> DesktopLocale {
    let env_locale = std::env::var("RUST_SREC_LOCALE").ok();
    let system_locale = sys_locale::get_locale();
    resolve_initial_locale_from(
        saved_locale,
        env_locale.as_deref(),
        system_locale.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn parses_bcp47_and_posix_locale_tags() {
        assert_eq!(DesktopLocale::parse("en"), Some(DesktopLocale::En));
        assert_eq!(DesktopLocale::parse("en-US"), Some(DesktopLocale::En));
        assert_eq!(DesktopLocale::parse("en_GB.UTF-8"), Some(DesktopLocale::En));
        assert_eq!(DesktopLocale::parse("zh-CN"), Some(DesktopLocale::ZhCn));
        assert_eq!(
            DesktopLocale::parse("zh_CN.UTF-8"),
            Some(DesktopLocale::ZhCn)
        );
        assert_eq!(
            DesktopLocale::parse("zh-Hans-SG"),
            Some(DesktopLocale::ZhCn)
        );
        assert_eq!(DesktopLocale::parse("zh-TW"), Some(DesktopLocale::ZhCn));
        assert_eq!(DesktopLocale::parse("zh"), Some(DesktopLocale::ZhCn));
        assert_eq!(
            DesktopLocale::parse("  ZH_cn@euro "),
            Some(DesktopLocale::ZhCn)
        );

        assert_eq!(DesktopLocale::parse(""), None);
        assert_eq!(DesktopLocale::parse("   "), None);
        assert_eq!(DesktopLocale::parse("C"), None);
        assert_eq!(DesktopLocale::parse("POSIX"), None);
        assert_eq!(DesktopLocale::parse("fr-FR"), None);
        assert_eq!(DesktopLocale::parse("ja-JP"), None);
    }

    #[test]
    fn initial_locale_prefers_saved_then_env_then_system_then_default() {
        assert_eq!(
            resolve_initial_locale_from(Some(DesktopLocale::ZhCn), Some("en"), Some("en-US")),
            DesktopLocale::ZhCn
        );
        assert_eq!(
            resolve_initial_locale_from(None, Some("zh_CN"), Some("en-US")),
            DesktopLocale::ZhCn
        );
        assert_eq!(
            resolve_initial_locale_from(None, Some("ja-JP"), Some("zh-CN")),
            DesktopLocale::ZhCn
        );
        assert_eq!(
            resolve_initial_locale_from(None, None, Some("fr-FR")),
            DesktopLocale::En
        );
        assert_eq!(
            resolve_initial_locale_from(None, None, None),
            DesktopLocale::En
        );
    }

    #[test]
    fn locale_catalogs_define_identical_non_empty_keys() {
        let backend = crate::_rust_i18n_backend();
        let catalog = |locale: DesktopLocale| {
            backend
                .messages_for_locale(locale.as_str())
                .unwrap_or_else(|| panic!("{} catalog is embedded", locale.as_str()))
        };

        let en_entries = catalog(DesktopLocale::En);
        let en_keys: BTreeSet<String> = en_entries
            .iter()
            .map(|(k, _)| k.clone().into_owned())
            .collect();

        for &locale in DesktopLocale::ALL {
            let entries = catalog(locale);
            let keys: BTreeSet<String> = entries
                .iter()
                .map(|(k, _)| k.clone().into_owned())
                .collect();

            assert_eq!(
                en_keys.difference(&keys).collect::<Vec<_>>(),
                Vec::<&String>::new(),
                "keys missing from {}.yml",
                locale.as_str()
            );
            assert_eq!(
                keys.difference(&en_keys).collect::<Vec<_>>(),
                Vec::<&String>::new(),
                "extra keys in {}.yml missing from en.yml",
                locale.as_str()
            );

            for (key, value) in entries {
                assert!(
                    !value.trim().is_empty(),
                    "{} key {key:?} is empty",
                    locale.as_str()
                );
                assert_ne!(
                    value,
                    key,
                    "{} key {key:?} fell back to raw key",
                    locale.as_str()
                );
            }
        }
    }
}
