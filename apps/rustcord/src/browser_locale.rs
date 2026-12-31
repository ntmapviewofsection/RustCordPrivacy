//! The language and time zone in RustCord's client identity: the PC's, the
//! way a browser on it reports them, because that is what Discord's own
//! login page sends at sign-in (see `discord::fingerprint`, #153).
//!
//! The time zone is the system's. The languages are those the login page
//! last reported, kept in `browser-languages.json` together with the PC's
//! languages at the time. Before any login page, or once the PC's languages
//! have changed, they are the ones WebView2 has for the PC's language.
//!
//! # ⚠️ Privacy mode (this fork)
//!
//! This file has been changed so that **the PC's real languages and time
//! zone are never sent to Discord**. Instead:
//!
//! * [`load`] calls `discord::fingerprint::set_random_identity_locale()` to
//!   install a random, self-consistent `(navigator.languages, IANA zone)`
//!   pair for this session.
//! * [`from_login_page`] does **not** accept the languages or zone the login
//!   webview reports — it keeps the randomized values from [`load`]. It
//!   still reads the account's own locale out of the login answer (that is
//!   a per-account UI setting, not a fingerprint).
//! * Nothing is persisted to `browser-languages.json` any more.
//!
//! **The login webview must be spoofed to report the same randomized
//! identity** via `apps/rustcord/src/login-handoff.js` (override
//! `navigator.languages`, `navigator.language`,
//! `Intl.DateTimeFormat().resolvedOptions().timeZone`). Otherwise Discord
//! sees a login page saying "en-US / UTC" handing over to a REST session
//! saying "de / Europe/Berlin" — exactly the #153 failure mode this module
//! was written to avoid. [`from_login_page`] logs a warning if it detects
//! such a mismatch, but it cannot fix it.
//!
//! Trade-off: because the identity is regenerated every launch (no
//! persistence), Discord sees a new "device" each time the app starts. That
//! is the price of privacy — it looks like opening a fresh incognito tab.
//! If you'd rather have a stable per-install identity, persist the pair in
//! [`load`] yourself; see the comment there.

#![allow(dead_code)] // helpers below are unused in privacy mode

use serde_json::Value;

fn file() -> Option<std::path::PathBuf> {
    crate::paths::config_dir().map(|d| d.join("browser-languages.json"))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// At startup, before the first request.
///
/// PRIVACY: the PC's real languages and time zone are NOT used. A random,
/// self-consistent pair is installed for this session instead.
pub fn load() {
    // Install a fresh random (languages, zone) pair. This replaces what used
    // to be `iana_time_zone::get_timezone()` + `pc_languages()` /
    // `browser_languages()` / `browser-languages.json` logic.
    discord::fingerprint::set_random_identity_locale();
    log::info!(
        "identity: languages {} (privacy-randomized; the PC's real locale and zone are not sent)",
        discord::fingerprint::languages().join(", ")
    );

    // If you'd rather keep one stable random identity per install (fewer
    // "new device" flags from Discord, but linkable across launches), do this:
    //
    //     let saved = file().and_then(|f| std::fs::read(f).ok())
    //         .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    //     let applied = saved.as_ref().is_some_and(|v| {
    //         discord::fingerprint::set_languages(&strings(&v["languages"]))
    //             && v["zone"].as_str().is_some_and(discord::fingerprint::set_timezone)
    //     });
    //     if !applied {
    //         discord::fingerprint::set_random_identity_locale();
    //         if let Some(f) = file() {
    //             let _ = std::fs::write(f, serde_json::json!({
    //                 "languages": discord::fingerprint::languages(),
    //                 "zone": discord::fingerprint::timezone(),
    //             }).to_string());
    //         }
    //     }
    //
    // (That reintroduces cross-launch linkability; not recommended for
    // "max privacy".)
}

/// What the login page reported (`env:` in login-handoff.js): its languages,
/// its time zone and, with the login answer, the account's language. Taken
/// at once, so the login it hands over next is used with the same.
///
/// PRIVACY: only the account's own locale is accepted from the login page.
/// The languages and zone reported by the webview are ignored — the
/// randomized identity installed by [`load`] is kept. The webview must be
/// spoofed (login-handoff.js) to report the same values, so that the login
/// page and the REST session Discord sees agree with each other (#153).
pub fn from_login_page(text: &str) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };

    // Account locale: this is the account's own UI language, not a
    // fingerprint. Applied as before.
    if let Some(locale) = v["locale"].as_str() {
        discord::http::set_account_locale(locale);
    }

    // Verify the webview was spoofed to match our randomized identity.
    // Never overwrite our values with the webview's — that would leak the
    // PC's real locale/zone back in. A warning here means the login page's
    // navigator.* / Intl overrides in login-handoff.js are missing or wrong.
    let reported_languages = strings(&v["languages"]);
    if reported_languages != discord::fingerprint::languages() {
        log::warn!(
            "identity: login page reports languages [{}] but randomized identity is [{}]; \
             the webview spoof in login-handoff.js appears to be missing or broken — \
             Discord may end this login (#153)",
            reported_languages.join(", "),
            discord::fingerprint::languages().join(", ")
        );
    }
    let reported_zone = v["zone"].as_str();
    if reported_zone != discord::fingerprint::timezone().as_deref() {
        log::warn!(
            "identity: login page reports time zone {:?} but randomized identity is {:?}; \
             the webview spoof in login-handoff.js appears to be missing or broken — \
             Discord may end this login (#153)",
            reported_zone,
            discord::fingerprint::timezone()
        );
    }
}

// ---------------------------------------------------------------------------
// Everything below is unchanged from upstream. It is no longer called by
// `load` / `from_login_page` in privacy mode, but it is kept so the file
// stays buildable if privacy mode is toggled off, and so the upstream tests
// keep passing. `#![allow(dead_code)]` at the top suppresses the warnings.
// ---------------------------------------------------------------------------

/// The PC's display languages, most wanted first ("pt-BR", "en-US").
#[cfg(windows)]
fn pc_languages() -> Vec<String> {
    use windows::core::PWSTR;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: the first call only measures; the second fills a buffer of
    // the length it asked for.
    let list = unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR::null(), &mut len).is_err() || len == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR(buf.as_mut_ptr()), &mut len).is_err() {
            return Vec::new();
        }
        buf
    };
    // A list of NUL-terminated names, ended by an empty one.
    list.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

/// The PC's languages from the usual variables ("pt_BR.UTF-8" → "pt-BR").
#[cfg(not(windows))]
fn pc_languages() -> Vec<String> {
    let list = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default();
    list.split(':')
        .map(|l| l.split(['.', '@']).next().unwrap_or("").replace('_', "-"))
        .filter(|l| !l.is_empty() && l != "C" && l != "POSIX")
        .collect()
}

/// WebView2's own languages (its default `navigator.languages`) for each
/// interface language it has: read from the runtime's `Locales\*.pak`
/// (158, 2026-12-06), and the same as its login page reported for pt-BR,
/// fr, es-MX and ru.
#[cfg(windows)]
const WEBVIEW2_LANGUAGES: &[(&str, &str)] = &[
    ("af", "af,en-ZA,en,en-GB,en-US"), ("am", "am,en,en-US"), ("ar", "ar,en,en-GB,en-US"), ("as", "as,en-IN,en,en-GB,en-US"),
    ("az", "az,ru,en,en-GB,en-US"), ("bg", "bg,en,en-GB,en-US"), ("bn-IN", "bn-IN,en-IN,en,en-GB,en-US"), ("bs", "bs,en,en-GB,en-US"),
    ("ca", "ca,es,es-ES,en,en-GB,en-US"), ("cs", "cs,en,en-GB,en-US"), ("cy", "cy,en-GB,en,en-US"), ("da", "da,en,en-GB,en-US"),
    ("de", "de,de-DE,en,en-GB,en-US"), ("el", "el,en,en-GB,en-US"), ("en-GB", "en-GB,en,en-US"), ("en-US", "en-US,en"),
    ("es", "es,es-ES,en,en-GB,en-US"), ("es-419", "es-419,es,es-ES,en,en-GB,en-US"), ("et", "et,en,en-GB,en-US"),
    ("eu", "eu,es,es-ES,en,en-GB,en-US"), ("fa", "fa,en,en-GB,en-US"), ("fi", "fi,en,en-GB,en-US"), ("fil", "fil,en,en-US"),
    ("fr", "fr,fr-FR,en,en-GB,en-US"), ("fr-CA", "fr-CA,fr,fr-FR,en-CA,en,en-US,en-GB"), ("ga", "ga,en,en-GB,en-US"), ("gd", "gd,en-GB,en,en-US"),
    ("gl", "gl,es-ES,es,en,en-GB,en-US"), ("gu", "gu,en-IN,en,en-GB,en-US"), ("he", "he,en,en-GB,en-US"), ("hi", "hi,en-IN,en,en-GB,en-US"),
    ("hr", "hr,en,en-GB,en-US"), ("hu", "hu,en,en-GB,en-US"), ("id", "id,en,en-GB,en-US"), ("is", "is,en,en-GB,en-US"),
    ("it", "it,it-IT,en,en-GB,en-US"), ("ja", "ja,en,en-GB,en-US"), ("ka", "ka,en,en-GB,en-US"), ("kk", "kk,ru,en,en-GB,en-US"),
    ("km", "km,en,en-GB,en-US"), ("kn", "kn,en-IN,en,en-GB,en-US"), ("ko", "ko,en,en-US"), ("kok", "kok,en-IN,en,en-GB,en-US"),
    ("lb", "lb,de,de-DE,en,en-GB,en-US"), ("lo", "lo,fr,fr-FR,en,en-GB,en-US"), ("lt", "lt,en,en-GB,en-US"), ("lv", "lv,en,en-GB,en-US"),
    ("mi", "mi,en-NZ,en,en-GB,en-US"), ("mk", "mk,en,en-GB,en-US"), ("ml", "ml,en-IN,en,en-GB,en-US"), ("mr", "mr,en-IN,en,en-GB,en-US"),
    ("ms", "ms,en,en-GB,en-US"), ("mt", "mt,en,en-GB,en-US"), ("nb", "nb,no,en,en-GB,en-US"), ("ne", "ne,en-IN,en,en-GB,en-US"),
    ("nl", "nl,en,en-GB,en-US"), ("nn", "nn,nb,no,en,en-GB,en-US"), ("or", "or,en-IN,en,en-GB,en-US"), ("pa", "pa,en-IN,en,en-GB,en-US"),
    ("pl", "pl,en,en-GB,en-US"), ("pt-BR", "pt-BR,pt,en,en-GB,en-US"), ("pt-PT", "pt-PT,pt,pt-BR,en,en-US,en-GB"),
    ("qu", "qu,es-PE,es-419,es,es-ES,en,en-US,en-GB"), ("ro", "ro,en,en-GB,en-US"), ("ru", "ru,en,en-GB,en-US"), ("sk", "sk,en,en-GB,en-US"),
    ("sl", "sl,en,en-GB,en-US"), ("sq", "sq,en,en-GB,en-US"), ("sr", "sr,sr-Cyrl-RS,sr-Latn-RS,en,en-GB,en-US"),
    ("sr-Cyrl-BA", "sr-Cyrl-BA,sr,en,en-GB,en-US"), ("sr-Latn-RS", "sr-Latn-RS,sr-Cyrl-RS,en,en-GB,en-US"), ("sv", "sv,en,en-GB,en-US"),
    ("ta", "ta,en-IN,en,en-GB,en-US"), ("te", "te,en-IN,en,en-GB,en-US"), ("th", "th,en,en-GB,en-US"), ("tr", "tr,en,en-GB,en-US"),
    ("tt", "tt,ru,en,en-GB,en-US"), ("ug", "ug,zh-CN,en,en-GB,en-US"), ("uk", "uk,en,en-GB,en-US"), ("ur", "ur,en,en-GB,en-US"),
    ("vi", "vi,en,en-GB,en-US"), ("zh-CN", "zh-CN,en,en-GB,en-US"), ("zh-TW", "zh-TW,en,en-GB,en-US"),
];

/// The interface language WebView2 picks for a PC language, by Chromium's
/// rules: the language itself if there is one ("pt-BR", "fr-CA"), Latin
/// American Spanish as es-419, Traditional Chinese as zh-TW, Commonwealth
/// English as en-GB, else the language alone ("fr-FR" → fr); en-US failing all.
#[cfg(windows)]
fn webview_locale(tag: &str) -> &'static str {
    let pick = |name: &str| WEBVIEW2_LANGUAGES.iter().map(|(l, _)| *l).find(|l| l.eq_ignore_ascii_case(name));
    if let Some(l) = pick(tag) {
        return l;
    }
    let lower = tag.to_ascii_lowercase();
    let mut parts = lower.split('-');
    let lang = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    let region = rest.iter().copied().find(|p| p.len() == 2 || p.len() == 3).unwrap_or("");
    let script = rest.iter().copied().find(|p| p.len() == 4).unwrap_or("");
    let name = match lang {
        "es" if !region.is_empty() && region != "es" => "es-419",
        "pt" => if region == "br" { "pt-BR" } else { "pt-PT" },
        "zh" => if script == "hant" || matches!(region, "tw" | "hk" | "mo") { "zh-TW" } else { "zh-CN" },
        "en" => if matches!(region, "gb" | "au" | "ca" | "ie" | "in" | "nz" | "za") { "en-GB" } else { "en-US" },
        "no" => "nb",
        "iw" => "he",
        "tl" => "fil",
        _ => lang,
    };
    pick(name).unwrap_or("en-US")
}

/// The languages WebView2 on this PC reports, as its login page would.
#[cfg(windows)]
fn browser_languages(pc: &[String]) -> Vec<String> {
    let locale = pc.first().map_or("en-US", |t| webview_locale(t));
    let list = WEBVIEW2_LANGUAGES.iter().find(|(l, _)| *l == locale).map_or("en-US,en", |(_, v)| v);
    list.split(',').map(String::from).collect()
}

/// Elsewhere the page's engine (WebKit) reports the system's languages.
#[cfg(not(windows))]
fn browser_languages(pc: &[String]) -> Vec<String> {
    if pc.is_empty() {
        vec!["en-US".into()]
    } else {
        pc.to_vec()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn browser_languages_are_webview2s() {
        let l = |v: &str| v.split(',').map(String::from).collect::<Vec<_>>();
        // What the login page itself reported for these (2026-12-06).
        for (pc, want) in [
            ("pt-BR", "pt-BR,pt,en,en-GB,en-US"),
            ("fr-FR", "fr,fr-FR,en,en-GB,en-US"),
            ("es-MX", "es-419,es,es-ES,en,en-GB,en-US"),
            ("ru-RU", "ru,en,en-GB,en-US"),
            ("en-US", "en-US,en"),
        ] {
            assert_eq!(browser_languages(&l(pc)), l(want), "{pc}");
        }
        for (pc, want) in [("es-ES", "es"), ("en-AU", "en-GB"), ("zh-HK", "zh-TW"), ("zh-Hans-CN", "zh-CN"), ("fr-CA", "fr-CA"), ("nb-NO", "nb"), ("xx-YY", "en-US")] {
            assert_eq!(webview_locale(pc), want, "{pc}");
        }
        assert_eq!(browser_languages(&[]), l("en-US,en"));
    }
}
