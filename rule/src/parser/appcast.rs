use chrono::{DateTime, FixedOffset, NaiveDateTime, ParseError, Utc};
use roxmltree::{ExpandedName, Node};

#[derive(Debug)]
struct AppItem<'a> {
    version: String,
    short_version: String,
    channel: String,
    pub_date: DateTime<Utc>,
    download_url: Option<&'a str>,
}

pub(crate) fn parse_appcast(
    text: &str,
    include_download: bool,
) -> Option<(String, Option<String>)> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let sparkle = doc
        .root_element()
        .namespaces()
        .find(|ns| ns.name() == Some("sparkle"))
        .map(roxmltree::Namespace::uri);

    let items = doc
        .descendants()
        .filter(|e| e.has_tag_name("item"))
        .map(|item| parse_item(item, sparkle))
        .filter(|v| v.channel != "beta");
    let latest = items.clone().max_by_key(|v| v.pub_date)?;
    let download_url = if include_download {
        latest
            .download_url
            .or_else(|| {
                items
                    .filter(|v| {
                        v.version == latest.version && v.short_version == latest.short_version
                    })
                    .find_map(|v| v.download_url)
            })
            .map(str::to_owned)
    } else {
        None
    };
    let version = if latest.version.contains('.') {
        latest.version
    } else {
        latest.short_version
    };
    Some((version, download_url))
}

#[cfg(test)]
#[test]
fn wechat_uses_the_installer_for_the_selected_build() {
    let feed = r#"
        <rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel>
          <item>
            <sparkle:version>270601</sparkle:version>
            <sparkle:shortVersionString>4.2.1.9</sparkle:shortVersionString>
            <pubDate>Tue, 24 Nov 2026 16:24:27 +0800</pubDate>
            <enclosure url="https://dldir1v6.qq.com/weixin/Universal/Mac/xWeChatMac_universal_4.2.1.9_270601.dmg?t=1795508667" />
          </item>
          <item>
            <sparkle:version>270601</sparkle:version>
            <sparkle:shortVersionString>4.2.1.9</sparkle:shortVersionString>
            <pubDate>Tue, 24 Nov 2026 16:24:27 +0800</pubDate>
            <link>https://mac.weixin.qq.com/</link>
          </item>
        </channel></rss>"#;
    let (version, url) = parse_appcast(feed, true).unwrap();
    assert_eq!(version, "4.2.1.9");
    assert_eq!(
        url.as_deref(),
        Some(
            "https://dldir1v6.qq.com/weixin/Universal/Mac/xWeChatMac_universal_4.2.1.9_270601.dmg?t=1795508667"
        )
    );
    assert_eq!(parse_appcast(feed, false), Some((version, None)));
}

#[cfg(target_os = "macos")]
pub(crate) fn parse_chatgpt_appcast(
    text: &str,
    installed_build: u64,
    arch: &str,
    os: &str,
) -> anyhow::Result<Option<String>> {
    const SPARKLE: &str = "http://www.andymatuschak.org/xml-namespaces/sparkle";
    let doc = roxmltree::Document::parse(text)?;
    let channel = doc
        .root_element()
        .children()
        .find(|node| node.has_tag_name("channel"))
        .ok_or_else(|| anyhow::anyhow!("ChatGPT 更新清单缺少 channel"))?;
    let os = macos_version(os)?;
    let mut best_build = installed_build;
    let mut best_version = None;
    for item in channel.children().filter(|node| node.has_tag_name("item")) {
        let field = |name| find_sparkle_text(&item, SPARKLE, name);
        let build = field("version")
            .ok_or_else(|| anyhow::anyhow!("ChatGPT 更新清单缺少构建号"))?
            .parse::<u64>()?;
        if build <= best_build
            || (arch != "arm64" && field("hardwareRequirements").as_deref() == Some("arm64"))
        {
            continue;
        }
        if let Some(minimum) = field("minimumSystemVersion")
            && os < macos_version(&minimum)?
        {
            continue;
        }
        let version = field("shortVersionString")
            .filter(|version| !version.is_empty())
            .ok_or_else(|| anyhow::anyhow!("ChatGPT 更新清单缺少版本号"))?;
        best_build = build;
        best_version = Some(version);
    }
    Ok(best_version)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn chatgpt_selects_a_newer_compatible_build() {
    let feed = r#"
        <rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel>
          <item>
            <sparkle:version>30607</sparkle:version>
            <sparkle:shortVersionString>26.1120.41243</sparkle:shortVersionString>
            <sparkle:minimumSystemVersion>13.0</sparkle:minimumSystemVersion>
            <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
          </item>
          <item>
            <sparkle:version>29803</sparkle:version>
            <sparkle:shortVersionString>26.1117.41037</sparkle:shortVersionString>
            <sparkle:minimumSystemVersion>13.0</sparkle:minimumSystemVersion>
            <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
          </item>
        </channel></rss>"#;

    assert_eq!(
        parse_chatgpt_appcast(feed, 29803, "arm64", "13.0.0")
            .unwrap()
            .as_deref(),
        Some("26.1120.41243")
    );
    for (build, arch, os) in [
        (30607, "arm64", "27.2.1"),
        (31000, "arm64", "27.2.1"),
        (29803, "arm64", "12.7.6"),
        (29803, "x64", "27.2.1"),
    ] {
        assert_eq!(parse_chatgpt_appcast(feed, build, arch, os).unwrap(), None);
    }
}

#[cfg(target_os = "macos")]
fn macos_version(version: &str) -> anyhow::Result<[u32; 3]> {
    let mut parts = [0; 3];
    for (part, value) in parts.iter_mut().zip(version.split('.')) {
        *part = value.parse()?;
    }
    Ok(parts)
}

fn parse_item<'a>(item: Node<'a, '_>, sparkle: Option<&str>) -> AppItem<'a> {
    let pub_date = find_text(&item, "pubDate")
        .unwrap_or_default()
        .replace("Web", "Wed");

    let version_title = find_text(&item, "title").unwrap_or_default();
    let mut version = String::new();
    let mut short_version = String::new();
    let mut channel = String::from("release");

    if let Some(ns) = sparkle {
        channel = find_sparkle_text(&item, ns, "channel").unwrap_or_else(|| "release".to_string());

        if let Some(v) = find_sparkle_text(&item, ns, "version") {
            version = v;
        }
        if let Some(sv) = find_sparkle_text(&item, ns, "shortVersionString") {
            short_version = sv;
        }

        if let Some(enclosure) = item.descendants().find(|e| e.has_tag_name("enclosure")) {
            for attr in enclosure
                .attributes()
                .filter(|a| a.namespace().unwrap_or_default() == ns)
            {
                match attr.name() {
                    "version" => version = attr.value().to_string(),
                    "shortVersionString" => short_version = attr.value().to_string(),
                    _ => {}
                }
            }
        }
    }

    if version.is_empty() {
        version = version_title;
    }

    AppItem {
        version,
        short_version,
        channel,
        pub_date: parse_dt(&pub_date).unwrap_or_else(|_| Utc::now()),
        download_url: item
            .children()
            .find(|child| child.has_tag_name("enclosure"))
            .and_then(|enclosure| enclosure.attribute("url"))
            .filter(|url| !url.is_empty()),
    }
}

fn find_text(item: &Node, tag: &str) -> Option<String> {
    item.descendants()
        .find(|e| e.has_tag_name(tag))
        .and_then(|e| e.text())
        .map(|t| t.trim().to_owned())
}

fn find_sparkle_text(item: &Node, ns: &str, tag: &str) -> Option<String> {
    let name = ExpandedName::from((ns, tag));
    item.descendants()
        .find(|e| e.has_tag_name(name))
        .and_then(|e| e.text())
        .map(|t| t.trim().to_owned())
}

fn parse_dt(pub_date: &str) -> Result<DateTime<Utc>, ParseError> {
    type ParseFunc = for<'a> fn(&'a str) -> Result<DateTime<FixedOffset>, ParseError>;

    let parsers: [ParseFunc; 4] = [
        DateTime::parse_from_rfc3339,
        DateTime::parse_from_rfc2822,
        |s| DateTime::parse_from_str(s, "%d, %a %b %Y %H:%M:%S %z"),
        |s| DateTime::parse_from_str(s, "%B %d, %Y %H:%M:%S %z"),
    ];

    for parser in &parsers {
        if let Ok(dt) = parser(pub_date) {
            return Ok(dt.to_utc());
        }
    }

    NaiveDateTime::parse_from_str(pub_date, "%Y-%m-%d %H:%M:%S").map(|d| d.and_utc())
}
