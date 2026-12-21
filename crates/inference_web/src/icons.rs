//! Embedded flat 2D SVG brand and hardware icons for node identity and the peer fleet bar.
//!
//! All SVGs are self-contained (`viewBox="0 0 24 24"`) with zero external URLs so dashboards
//! operate completely offline on a LAN.

/// All built-in icon identifiers accepted by `/api/v1/icons/{name}` and `--icon`.
pub const SUPPORTED_ICONS: &[&str] =
    &["apple", "nvidia", "amd", "acer", "intel", "linux", "server"];

const ICON_APPLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><path fill="#F8FAFC" d="M16.52 12.63c-.02-2.16 1.77-3.2 1.85-3.25-1.01-1.48-2.58-1.68-3.14-1.7-1.33-.14-2.61.79-3.29.79-.68 0-1.72-.77-2.83-.75-1.45.02-2.8.85-3.55 2.15-1.52 2.63-.39 6.53 1.09 8.67.72 1.04 1.58 2.21 2.71 2.17 1.09-.04 1.5-.7 2.82-.7 1.32 0 1.69.7 2.84.68 1.17-.02 1.91-1.06 2.63-2.11.83-1.21 1.17-2.38 1.19-2.44-.03-.01-2.29-.88-2.32-3.51zM14.37 6.26c.6-.73 1.01-1.74.9-2.76-.87.04-1.93.58-2.55 1.31-.55.64-1.04 1.67-.91 2.66.97.08 1.96-.49 2.56-1.21z"/></svg>"##;

const ICON_NVIDIA: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="2" y="2" width="20" height="20" rx="5" fill="#76B900" fill-opacity="0.16" stroke="#76B900" stroke-width="1.6"/><path d="M5.5 12c2.1-3.2 5.2-4.6 8.3-4.3 2.5.25 4.2 1.9 4.7 4.3-.7 2.7-2.9 4.4-6.1 4.4-2.8 0-5.1-1.4-6.9-4.4z" stroke="#76B900" stroke-width="1.7" stroke-linejoin="round"/><path d="M9.4 12c.7-1.4 2-2.1 3.4-2 1.4.1 2.4 1 2.6 2.2-.4 1.3-1.5 2.1-3 2.1-1.3 0-2.3-.8-3-2.3z" fill="#76B900"/><circle cx="12.6" cy="12" r="1.1" fill="#0F172A"/></svg>"##;

const ICON_AMD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="2" y="2" width="20" height="20" rx="5" fill="#ED1C24" fill-opacity="0.15" stroke="#ED1C24" stroke-width="1.6"/><path fill="#ED1C24" d="M6 6h12v12l-3.6-3.6V9.6H9.6L6 6z"/><path fill="#F8FAFC" d="M6 18v-5.8l3.5-3.5V14.5h5.8L11.8 18H6z"/></svg>"##;

const ICON_ACER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="2" y="2" width="20" height="20" rx="5" fill="#83B81A" fill-opacity="0.16" stroke="#83B81A" stroke-width="1.6"/><path d="M6.5 15.8c0-4.4 3.4-8.3 9.2-8.3h1.8v2.2c0 4.8-3.4 7.8-8.6 7.8H6.5v-1.7z" fill="#83B81A"/><path d="M8.8 15.2c1.7-2.2 4.1-3.8 6.8-4.7" stroke="#0F172A" stroke-width="1.6" stroke-linecap="round"/></svg>"##;

const ICON_INTEL: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="2" y="2" width="20" height="20" rx="5" fill="#0071C5" fill-opacity="0.18" stroke="#0071C5" stroke-width="1.6"/><path d="M5.5 14.5c2.2 2.4 7.1 3.1 11.2 1.1 1.3-.6 2.2-1.5 2.6-2.4" stroke="#38BDF8" stroke-width="1.8" stroke-linecap="round"/><rect x="8.2" y="6.8" width="2.4" height="2.4" rx="0.6" fill="#38BDF8"/><rect x="8.2" y="10.4" width="2.4" height="5.6" rx="0.8" fill="#F8FAFC"/><path d="M12.6 15.9v-5.5h2.2v.9c.5-.7 1.3-1 2.2-1 1.4 0 2.3.9 2.3 2.4v3.2h-2.2v-2.7c0-.7-.4-1.1-1-1.1-.7 0-1.3.5-1.3 1.2v2.6h-2.2z" fill="#F8FAFC"/></svg>"##;

const ICON_LINUX: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="2.5" y="3.5" width="19" height="17" rx="4" fill="#F59E0B" fill-opacity="0.14" stroke="#F59E0B" stroke-width="1.6"/><path d="M7.5 9.5L11 12.2 7.5 15" stroke="#F59E0B" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><line x1="12.5" y1="15" x2="17" y2="15" stroke="#F8FAFC" stroke-width="2" stroke-linecap="round"/></svg>"##;

const ICON_SERVER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><rect x="3" y="4" width="18" height="6.5" rx="2" fill="#22D3EE" fill-opacity="0.14" stroke="#22D3EE" stroke-width="1.6"/><rect x="3" y="13.5" width="18" height="6.5" rx="2" fill="#22D3EE" fill-opacity="0.14" stroke="#22D3EE" stroke-width="1.6"/><circle cx="7" cy="7.25" r="1.2" fill="#22D3EE"/><circle cx="7" cy="16.75" r="1.2" fill="#10B981"/><line x1="11" y1="7.25" x2="17" y2="7.25" stroke="#F8FAFC" stroke-width="1.6" stroke-linecap="round"/><line x1="11" y1="16.75" x2="17" y2="16.75" stroke="#F8FAFC" stroke-width="1.6" stroke-linecap="round"/></svg>"##;

/// Look up an embedded SVG icon by its normalized name.
pub fn icon_svg(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "apple" => Some(ICON_APPLE),
        "nvidia" => Some(ICON_NVIDIA),
        "amd" => Some(ICON_AMD),
        "acer" => Some(ICON_ACER),
        "intel" => Some(ICON_INTEL),
        "linux" => Some(ICON_LINUX),
        "server" => Some(ICON_SERVER),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn all_supported_icons_return_valid_inline_svgs() {
        for name in SUPPORTED_ICONS {
            let svg = icon_svg(name).expect("supported icon should resolve");
            assert!(svg.starts_with("<svg "));
            assert!(svg.contains("viewBox=\"0 0 24 24\""));
            assert!(svg.ends_with("</svg>"));
            assert!(!svg.contains("href="));
            assert!(!svg.contains("https://"));
        }
    }

    #[test]
    fn unknown_icon_returns_none() {
        assert!(icon_svg("unknown").is_none());
        assert!(icon_svg("").is_none());
    }
}
