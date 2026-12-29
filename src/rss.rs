//! WallpapersWide.com RSS URL builder, category slug normalizer, zero-copy XML link parser,
//! and direct download URL converter.

use crate::buf::{BufOverflow, StackBuf, parse_u32_ascii};

/// Base URL prefix for WallpapersWide RSS feeds.
pub const RSS_BASE_URL: &str = "https://wallpaperswide.com/rss/";

/// Base URL prefix for direct WallpapersWide `.jpg` downloads.
pub const DOWNLOAD_BASE_URL: &str = "https://wallpaperswide.com/download/";

/// The 27 standard WallpapersWide categories defined in the specification.
pub const CATEGORIES: [&str; 27] = [
    "Aero",
    "Animals",
    "Architecture",
    "Army",
    "Artistic",
    "Black and White",
    "Cartoons",
    "Celebrities",
    "City",
    "Computers",
    "Cute",
    "Elements",
    "Food and Drink",
    "Funny",
    "Games",
    "Girls",
    "Holidays",
    "Love",
    "Motors",
    "Movies",
    "Music",
    "Nature",
    "Seasons",
    "Space",
    "Sports",
    "Travel",
    "Vintage",
];

/// Feed mode passed to [`build_rss_url`].
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum RssMode<'a> {
    Top,
    Latest,
    Random,
    Favorites(&'a str),
    Category(&'a str),
}

/// Errors produced while validating or constructing WallpapersWide URLs.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum RssError {
    BufferOverflow,
    EmptyCategory,
    InvalidCategory,
    EmptyUsername,
    InvalidUsername,
    InvalidResolution,
    InvalidPage,
    InvalidLink,
    InvalidSlug,
}

impl From<BufOverflow> for RssError {
    fn from(_: BufOverflow) -> Self {
        Self::BufferOverflow
    }
}

/// Validates a `WIDTHxHEIGHT` resolution string (for example, `"1920x1080"`).
#[must_use]
pub fn is_valid_resolution(resolution: &str) -> bool {
    let bytes = resolution.as_bytes();
    let Some(x_pos) = bytes.iter().position(|&b| b == b'x') else {
        return false;
    };
    let w_bytes = &bytes[..x_pos];
    let h_bytes = &bytes[x_pos + 1..];
    match (parse_u32_ascii(w_bytes), parse_u32_ascii(h_bytes)) {
        (Some(w), Some(h)) => w > 0 && h > 0,
        _ => false,
    }
}

/// Normalizes a WallpapersWide category name into a URL slug without regex or heap allocation.
///
/// Lowercases ASCII letters and maps `&`, `'`, `` ` ``, and `' '` to `_`.
pub fn normalize_category_slug<const N: usize>(
    category: &str,
    out: &mut StackBuf<N>,
) -> Result<(), RssError> {
    let trimmed = category.trim_ascii();
    if trimmed.is_empty() {
        return Err(RssError::EmptyCategory);
    }
    for byte in trimmed.bytes() {
        let mapped = match byte {
            b'&' | b'\'' | b'`' | b' ' => b'_',
            b if is_safe_url_segment_byte(b) => b.to_ascii_lowercase(),
            _ => return Err(RssError::InvalidCategory),
        };
        out.push_byte(mapped)?;
    }
    Ok(())
}

/// Builds a WallpapersWide RSS feed URL into `out`, clearing any previous contents.
///
/// Format: `https://wallpaperswide.com/rss/{mode}-ds_wallpapers-r-{resolution}-p-{page}`
pub fn build_rss_url<const N: usize>(
    mode: RssMode<'_>,
    resolution: &str,
    page: u32,
    out: &mut StackBuf<N>,
) -> Result<(), RssError> {
    out.clear();
    if !is_valid_resolution(resolution) {
        return Err(RssError::InvalidResolution);
    }
    if page == 0 {
        return Err(RssError::InvalidPage);
    }

    let res = (|| -> Result<(), RssError> {
        out.push_str(RSS_BASE_URL)?;
        match mode {
            RssMode::Top => out.push_str("top")?,
            RssMode::Latest => out.push_str("latest")?,
            RssMode::Random => out.push_str("random")?,
            RssMode::Favorites(user) => {
                let trimmed = user.trim_ascii();
                if trimmed.is_empty() {
                    return Err(RssError::EmptyUsername);
                }
                if !trimmed.bytes().all(is_safe_url_segment_byte) {
                    return Err(RssError::InvalidUsername);
                }
                out.push_str("favorites-")?;
                out.push_str(trimmed)?;
            }
            RssMode::Category(cat) => {
                out.push_str("category-")?;
                normalize_category_slug(cat, out)?;
            }
        }
        out.push_str("-ds_wallpapers-r-")?;
        out.push_str(resolution)?;
        out.push_str("-p-")?;
        out.push_u32(page)?;
        Ok(())
    })();

    if res.is_err() {
        out.clear();
    }
    res
}

/// Builds a fallback public WallpapersWide RSS URL when the `-ds_wallpapers` feed yields no items.
///
/// Formats:
/// - `top` / `latest` / `random` -> `https://wallpaperswide.com/rss/{mode}_wallpapers.xml`
/// - `category` -> `https://wallpaperswide.com/rss/{category_slug}-desktop-wallpapers.xml`
pub fn build_fallback_rss_url<const N: usize>(
    mode: RssMode<'_>,
    out: &mut StackBuf<N>,
) -> Result<(), RssError> {
    out.clear();
    let res = (|| -> Result<(), RssError> {
        out.push_str(RSS_BASE_URL)?;
        match mode {
            RssMode::Top => out.push_str("top_wallpapers.xml")?,
            RssMode::Latest => out.push_str("latest_wallpapers.xml")?,
            RssMode::Random => out.push_str("random_wallpapers.xml")?,
            RssMode::Category(cat) => {
                normalize_category_slug(cat, out)?;
                out.push_str("-desktop-wallpapers.xml")?;
            }
            RssMode::Favorites(_) => return Err(RssError::InvalidLink),
        }
        Ok(())
    })();

    if res.is_err() {
        out.clear();
    }
    res
}

/// Extracts the wallpaper `{slug}` from an RSS `<link>` URL without allocating.
///
/// Example: `"https://wallpaperswide.com/mountain_sunset_2-wallpapers.html"` -> `Some("mountain_sunset_2")`.
#[must_use]
pub fn extract_slug(link: &str) -> Option<&str> {
    let trimmed = link.trim_ascii();
    let without_fragment = match trimmed.split_once('#') {
        Some((before, _)) => before,
        None => trimmed,
    };
    let without_query = match without_fragment.split_once('?') {
        Some((before, _)) => before,
        None => without_fragment,
    };
    let (_, filename) = without_query.rsplit_once('/')?;
    let slug = filename
        .strip_suffix("-wallpapers.html")
        .or_else(|| filename.strip_suffix(".html"))?;
    if slug.is_empty() || !slug.bytes().all(is_safe_url_segment_byte) {
        return None;
    }
    Some(slug)
}

/// Builds a direct `.jpg` download URL from a `{slug}` and `{resolution}` into `out`.
///
/// Format: `https://wallpaperswide.com/download/{slug}-wallpaper-{resolution}.jpg`
pub fn build_download_url<const N: usize>(
    slug: &str,
    resolution: &str,
    out: &mut StackBuf<N>,
) -> Result<(), RssError> {
    out.clear();
    if slug.is_empty() || !slug.bytes().all(is_safe_url_segment_byte) {
        return Err(RssError::InvalidSlug);
    }
    if !is_valid_resolution(resolution) {
        return Err(RssError::InvalidResolution);
    }

    let res = (|| -> Result<(), RssError> {
        out.push_str(DOWNLOAD_BASE_URL)?;
        out.push_str(slug)?;
        out.push_str("-wallpaper-")?;
        out.push_str(resolution)?;
        out.push_str(".jpg")?;
        Ok(())
    })();

    if res.is_err() {
        out.clear();
    }
    res
}

/// Converts an RSS `<link>` directly into a WallpapersWide `.jpg` download URL into `out`.
pub fn link_to_download_url<const N: usize>(
    link: &str,
    resolution: &str,
    out: &mut StackBuf<N>,
) -> Result<(), RssError> {
    let slug = extract_slug(link).ok_or(RssError::InvalidLink)?;
    build_download_url(slug, resolution, out)
}

/// Zero-copy iterator over `<link>...</link>` text values inside `<item>...</item>` elements.
#[derive(Clone, Copy)]
pub struct RssLinkIter<'a> {
    bytes: &'a [u8],
    pos: usize,
}

/// Returns a zero-copy iterator yielding every `<item><link>...</link></item>` URL in `xml`.
#[must_use]
pub const fn parse_rss_links(xml: &[u8]) -> RssLinkIter<'_> {
    RssLinkIter { bytes: xml, pos: 0 }
}

impl<'a> Iterator for RssLinkIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (body_start, item_end, next_pos) =
                find_tag_block(self.bytes, self.pos, b"<item", b"</item>")?;
            self.pos = next_pos;

            let item_body = &self.bytes[body_start..item_end];
            if let Some((link_start, link_end, _)) =
                find_tag_block(item_body, 0, b"<link", b"</link>")
            {
                let raw = unwrap_cdata(trim_ascii_bytes(&item_body[link_start..link_end]));
                if !raw.is_empty()
                    && let Ok(link_str) = core::str::from_utf8(raw)
                {
                    return Some(link_str);
                }
            }
        }
    }
}

/// Locates `<tag ...>body</tag>` starting at `from`, returning `(body_start, body_end, after_close)`.
fn find_tag_block(
    bytes: &[u8],
    mut from: usize,
    open_prefix: &[u8],
    close_tag: &[u8],
) -> Option<(usize, usize, usize)> {
    while from < bytes.len() {
        let rel_open = find_subslice(&bytes[from..], open_prefix)?;
        let open_pos = from + rel_open;
        let after_name = open_pos + open_prefix.len();
        if after_name >= bytes.len() {
            return None;
        }
        let boundary = bytes[after_name];
        if boundary != b'>' && !boundary.is_ascii_whitespace() && boundary != b'/' {
            from = after_name;
            continue;
        }
        let rel_gt = bytes[after_name..].iter().position(|&b| b == b'>')?;
        let gt_pos = after_name + rel_gt;
        // Skip self-closing tags such as `<link/>`.
        if gt_pos > open_pos && bytes[gt_pos - 1] == b'/' {
            from = gt_pos + 1;
            continue;
        }
        let body_start = gt_pos + 1;
        let rel_close = find_subslice(&bytes[body_start..], close_tag)?;
        let body_end = body_start + rel_close;
        let after_close = body_end + close_tag.len();
        return Some((body_start, body_end, after_close));
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn trim_ascii_bytes(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if first.is_ascii_whitespace() {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if last.is_ascii_whitespace() {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn unwrap_cdata(s: &[u8]) -> &[u8] {
    const PREFIX: &[u8] = b"<![CDATA[";
    const SUFFIX: &[u8] = b"]]>";
    if s.len() >= PREFIX.len() + SUFFIX.len() && s.starts_with(PREFIX) && s.ends_with(SUFFIX) {
        trim_ascii_bytes(&s[PREFIX.len()..s.len() - SUFFIX.len()])
    } else {
        s
    }
}

#[inline]
const fn is_safe_url_segment_byte(b: u8) -> bool {
    b > 0x20 && b < 0x7F && b != b'/' && b != b'?' && b != b'#' && b != b'\\'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_list_has_27_entries() {
        assert_eq!(CATEGORIES.len(), 27);
        assert_eq!(CATEGORIES[0], "Aero");
        assert_eq!(CATEGORIES[5], "Black and White");
        assert_eq!(CATEGORIES[21], "Nature");
        assert_eq!(CATEGORIES[26], "Vintage");
    }

    #[test]
    fn normalize_category_slug_matches_spec() {
        let mut buf = StackBuf::<64>::new();
        normalize_category_slug("Nature", &mut buf).unwrap();
        assert_eq!(buf.as_str(), "nature");

        buf.clear();
        normalize_category_slug("Black and White", &mut buf).unwrap();
        assert_eq!(buf.as_str(), "black_and_white");

        buf.clear();
        normalize_category_slug("Food and Drink", &mut buf).unwrap();
        assert_eq!(buf.as_str(), "food_and_drink");

        buf.clear();
        normalize_category_slug("Sun & Sky's `Best`", &mut buf).unwrap();
        assert_eq!(buf.as_str(), "sun___sky_s__best_");

        buf.clear();
        assert_eq!(
            normalize_category_slug("   ", &mut buf),
            Err(RssError::EmptyCategory)
        );
    }

    #[test]
    fn build_rss_url_all_five_modes() {
        let mut url = StackBuf::<256>::new();

        build_rss_url(RssMode::Top, "1920x1080", 1, &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://wallpaperswide.com/rss/top-ds_wallpapers-r-1920x1080-p-1"
        );

        build_rss_url(RssMode::Latest, "2560x1440", 3, &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://wallpaperswide.com/rss/latest-ds_wallpapers-r-2560x1440-p-3"
        );

        build_rss_url(RssMode::Random, "3840x2160", 1, &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://wallpaperswide.com/rss/random-ds_wallpapers-r-3840x2160-p-1"
        );

        build_rss_url(RssMode::Favorites("john_doe"), "1920x1080", 2, &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://wallpaperswide.com/rss/favorites-john_doe-ds_wallpapers-r-1920x1080-p-2"
        );

        build_rss_url(RssMode::Category("Black and White"), "1920x1080", 1, &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://wallpaperswide.com/rss/category-black_and_white-ds_wallpapers-r-1920x1080-p-1"
        );
    }

    #[test]
    fn build_rss_url_validates_inputs() {
        let mut url = StackBuf::<256>::new();
        assert_eq!(
            build_rss_url(RssMode::Top, "auto", 1, &mut url),
            Err(RssError::InvalidResolution)
        );
        assert_eq!(
            build_rss_url(RssMode::Top, "0x1080", 1, &mut url),
            Err(RssError::InvalidResolution)
        );
        assert_eq!(
            build_rss_url(RssMode::Top, "1920x1080", 0, &mut url),
            Err(RssError::InvalidPage)
        );
        assert_eq!(
            build_rss_url(RssMode::Favorites(""), "1920x1080", 1, &mut url),
            Err(RssError::EmptyUsername)
        );
        assert_eq!(
            build_rss_url(RssMode::Favorites("bad/user"), "1920x1080", 1, &mut url),
            Err(RssError::InvalidUsername)
        );
        assert!(url.is_empty());
    }

    #[test]
    fn extract_slug_and_convert_to_download_url() {
        assert_eq!(
            extract_slug("https://wallpaperswide.com/mountain_sunset_2-wallpapers.html"),
            Some("mountain_sunset_2")
        );
        assert_eq!(
            extract_slug("https://wallpaperswide.com/custom_page.html?ref=rss"),
            Some("custom_page")
        );
        assert_eq!(extract_slug("https://wallpaperswide.com/"), None);
        assert_eq!(extract_slug("no_slash.html"), None);
        assert_eq!(extract_slug("https://wallpaperswide.com/-wallpapers.html"), None);

        let mut out = StackBuf::<256>::new();
        link_to_download_url(
            "https://wallpaperswide.com/mountain_sunset_2-wallpapers.html",
            "1920x1080",
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out.as_str(),
            "https://wallpaperswide.com/download/mountain_sunset_2-wallpaper-1920x1080.jpg"
        );
    }

    #[test]
    fn zero_copy_rss_parser_extracts_item_links_only() {
        let sample_rss = br#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>WallpapersWide.com</title>
    <link>https://wallpaperswide.com/</link>
    <itemized>
      <link>https://wallpaperswide.com/should_skip-wallpapers.html</link>
    </itemized>
    <item>
      <title>Mountain Sunset 2</title>
      <link>https://wallpaperswide.com/mountain_sunset_2-wallpapers.html</link>
    </item>
    <item attr="1">
      <title>Missing link item</title>
      <link/>
    </item>
    <item>
      <title>Night City</title>
      <link>
        <![CDATA[ https://wallpaperswide.com/night_city_lights-wallpapers.html ]]>
      </link>
    </item>
    <item>
      <title>Forest Mist</title>
      <link type="text/html">https://wallpaperswide.com/forest_mist.html</link>
    </item>
  </channel>
</rss>"#;

        let mut iter = parse_rss_links(sample_rss);
        let first = iter.next().unwrap();
        let second = iter.next().unwrap();
        let third = iter.next().unwrap();
        assert_eq!(iter.next(), None);

        assert_eq!(
            first,
            "https://wallpaperswide.com/mountain_sunset_2-wallpapers.html"
        );
        assert_eq!(
            second,
            "https://wallpaperswide.com/night_city_lights-wallpapers.html"
        );
        assert_eq!(third, "https://wallpaperswide.com/forest_mist.html");

        // Verify zero-copy: returned &str pointers lie inside sample_rss buffer.
        let base = sample_rss.as_ptr() as usize;
        let end = base + sample_rss.len();
        for link in [first, second, third] {
            let ptr = link.as_ptr() as usize;
            assert!(ptr >= base && ptr + link.len() <= end);
        }

        // Convert all parsed links to download URLs using a single reused stack buffer.
        let mut dl = StackBuf::<256>::new();
        link_to_download_url(first, "2560x1440", &mut dl).unwrap();
        assert_eq!(
            dl.as_str(),
            "https://wallpaperswide.com/download/mountain_sunset_2-wallpaper-2560x1440.jpg"
        );
        link_to_download_url(second, "2560x1440", &mut dl).unwrap();
        assert_eq!(
            dl.as_str(),
            "https://wallpaperswide.com/download/night_city_lights-wallpaper-2560x1440.jpg"
        );
        link_to_download_url(third, "2560x1440", &mut dl).unwrap();
        assert_eq!(
            dl.as_str(),
            "https://wallpaperswide.com/download/forest_mist-wallpaper-2560x1440.jpg"
        );
    }

    #[test]
    fn build_fallback_rss_url_matches_public_feeds() {
        let mut url = StackBuf::<256>::new();

        build_fallback_rss_url(RssMode::Top, &mut url).unwrap();
        assert_eq!(url.as_str(), "https://wallpaperswide.com/rss/top_wallpapers.xml");

        build_fallback_rss_url(RssMode::Latest, &mut url).unwrap();
        assert_eq!(url.as_str(), "https://wallpaperswide.com/rss/latest_wallpapers.xml");

        build_fallback_rss_url(RssMode::Random, &mut url).unwrap();
        assert_eq!(url.as_str(), "https://wallpaperswide.com/rss/random_wallpapers.xml");

        build_fallback_rss_url(RssMode::Category("Black and White"), &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://wallpaperswide.com/rss/black_and_white-desktop-wallpapers.xml"
        );

        assert_eq!(
            build_fallback_rss_url(RssMode::Favorites("alice"), &mut url),
            Err(RssError::InvalidLink)
        );
    }

    #[test]
    fn rss_parser_handles_truncated_or_empty_xml_without_panicking() {
        assert_eq!(parse_rss_links(b"").next(), None);
        assert_eq!(parse_rss_links(b"<rss><item><link>unclosed").next(), None);
        assert_eq!(parse_rss_links(b"<item><link></link></item>").next(), None);
    }
}
