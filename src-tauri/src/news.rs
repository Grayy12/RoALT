#[cfg(test)]
mod tests;

use serde::Deserialize;

use crate::model::{Extras, Feature, News, NewsItem, NewsSource, Sponsor, Stance};

const RELEASES: &str = "https://api.github.com/repos/inspectsoftware/RoALT/releases?per_page=5";
const ANNOUNCEMENTS: &str = "https://devforum.roblox.com/c/updates/announcements/36.json";
const RELEASE_NOTES: &str = "https://devforum.roblox.com/c/updates/release-notes/62.json";
const NEWSROOM: &str = "https://about.roblox.com/newsroom";
const MAX_BODY: usize = 3_000_000;
const PER_SOURCE: usize = 6;
const MAX_NOTES: usize = 20_000;

pub async fn fetch() -> News {
    let Some(http) = crate::http::client("news") else {
        return News { items: vec![], failed: vec![NewsSource::Roalt, NewsSource::Devforum, NewsSource::Newsroom] };
    };
    let (releases, announcements, notes, newsroom) =
        tokio::join!(get(&http, RELEASES), get(&http, ANNOUNCEMENTS), get(&http, RELEASE_NOTES), get(&http, NEWSROOM));
    let mut items = Vec::new();
    let mut failed = Vec::new();
    let mut take = |source, got: Option<Vec<NewsItem>>| match got {
        Some(list) => items.extend(list),
        None => {
            if !failed.contains(&source) {
                failed.push(source);
            }
        }
    };
    take(NewsSource::Roalt, releases.as_deref().and_then(parse_releases));
    let forum: Vec<_> = [announcements, notes].iter().flatten().filter_map(|b| parse_devforum(b)).flatten().collect();
    take(NewsSource::Devforum, (!forum.is_empty()).then_some(forum));
    take(NewsSource::Newsroom, newsroom.as_deref().map(parse_newsroom).filter(|l| !l.is_empty()));
    items.sort_by(|a, b| b.published.cmp(&a.published));
    News { items, failed }
}

const EXTRAS: &str = "https://roalt.dev/app.json";
const MAX_EXTRAS: usize = 10_000;
const MAX_SPONSOR_NAME: usize = 40;
const MAX_SPONSOR_TEXT: usize = 140;
const MAX_SUPPORTERS: usize = 200;
const MAX_SUPPORTER_NAME: usize = 32;

pub async fn extras() -> Extras {
    let Some(http) = crate::http::client("extras") else { return Extras::default() };
    crate::http::note(EXTRAS, Feature::Extras);
    crate::http::text("extras", http.get(EXTRAS).send().await, MAX_EXTRAS)
        .await
        .map(|b| parse_extras(&b))
        .unwrap_or_default()
}

fn line(s: &str, max: usize) -> String {
    let plain: String = s.chars().filter(|c| !c.is_control() || c.is_whitespace()).collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

fn parse_extras(body: &str) -> Extras {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body).inspect_err(|e| log::info!("extras: unreadable: {e}"))
    else {
        return Extras::default();
    };
    let field = |o: &serde_json::Value, k: &str, max| {
        o.get(k).and_then(|s| s.as_str()).map(|s| line(s, max)).filter(|s| !s.is_empty())
    };
    let sponsor = v.get("sponsor").and_then(|s| {
        Some(Sponsor { name: field(s, "name", MAX_SPONSOR_NAME)?, text: field(s, "text", MAX_SPONSOR_TEXT)? })
    });
    let supporters = v
        .get("supporters")
        .and_then(|l| l.as_array())
        .map(|l| {
            l.iter()
                .filter_map(|n| n.as_str())
                .map(|n| line(n, MAX_SUPPORTER_NAME))
                .filter(|n| !n.is_empty())
                .take(MAX_SUPPORTERS)
                .collect()
        })
        .unwrap_or_default();
    let stances = v
        .get("stances")
        .and_then(|o| o.as_object())
        .map(|o| {
            o.iter()
                .filter(|(k, _)| STANCE_KEYS.contains(&k.as_str()))
                .filter_map(|(k, s)| Some((k.clone(), stance(s)?)))
                .collect()
        })
        .unwrap_or_default();
    Extras { sponsor, supporters, stances }
}

const STANCE_KEYS: [&str; 6] = ["multi", "antiAfk", "customFlags", "bandwidth", "remoteInput", "mods"];
const STANCE_HOSTS: [&str; 4] = ["www.roblox.com", "devforum.roblox.com", "en.help.roblox.com", "learn.microsoft.com"];

fn stance(v: &serde_json::Value) -> Option<Stance> {
    let level = serde_json::from_value(v.get("level")?.clone()).ok()?;
    let text = |k: &str| v.get(k).and_then(|s| s.as_str());
    let url = text("url")
        .and_then(|u| reqwest::Url::parse(u).ok())
        .filter(|u| crate::self_update::allowed(u, &STANCE_HOSTS))
        .map(String::from);
    let date = |d: &&str| {
        d.len() == 10
            && d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
    };
    let changed = text("changed").filter(date).map(str::to_owned);
    Some(Stance { level, url, changed })
}

async fn get(http: &reqwest::Client, url: &str) -> Option<String> {
    let host = url.split('/').nth(2).unwrap_or(url);
    crate::http::note(url, Feature::News);
    crate::http::text(&format!("news: {host}"), http.get(url).send().await, MAX_BODY).await
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn plain_version(v: &str) -> bool {
    let parts: Vec<_> = v.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_releases(body: &str) -> Option<Vec<NewsItem>> {
    let list: Vec<Release> =
        serde_json::from_str(body).inspect_err(|e| log::info!("news: GitHub's answer unreadable: {e}")).ok()?;
    Some(
        list.into_iter()
            .filter(|r| !r.draft && !r.prerelease)
            .filter_map(|r| {
                let version = r.tag_name.strip_prefix('v').filter(|v| plain_version(v))?.to_owned();
                Some(NewsItem {
                    id: format!("roalt:{version}"),
                    source: NewsSource::Roalt,
                    title: format!("RoALT {version}"),
                    summary: r.body.unwrap_or_default().chars().take(MAX_NOTES).collect(),
                    url: format!("https://github.com/inspectsoftware/RoALT/releases/tag/v{version}"),
                    published: r.published_at?,
                    version: Some(version),
                })
            })
            .take(PER_SOURCE)
            .collect(),
    )
}

#[derive(Deserialize)]
struct Category {
    topic_list: TopicList,
}

#[derive(Deserialize)]
struct TopicList {
    topics: Vec<Topic>,
}

#[derive(Deserialize)]
struct Topic {
    id: u64,
    title: String,
    slug: String,
    created_at: String,
    #[serde(default)]
    excerpt: Option<String>,
}

fn plain_slug(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn parse_devforum(body: &str) -> Option<Vec<NewsItem>> {
    let c: Category =
        serde_json::from_str(body).inspect_err(|e| log::info!("news: DevForum's answer unreadable: {e}")).ok()?;
    let mut topics: Vec<_> = c.topic_list.topics.into_iter().filter(|t| !t.slug.starts_with("about-the-")).collect();
    topics.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Some(
        topics
            .into_iter()
            .take(PER_SOURCE)
            .map(|t| NewsItem {
                id: format!("devforum:{}", t.id),
                source: NewsSource::Devforum,
                title: t.title.trim().to_owned(),
                summary: t.excerpt.as_deref().map(text).unwrap_or_default(),
                url: format!(
                    "https://devforum.roblox.com/t/{}/{}",
                    if plain_slug(&t.slug) { &t.slug } else { "topic" },
                    t.id
                ),
                published: t.created_at,
                version: None,
            })
            .collect(),
    )
}

fn parse_newsroom(html: &str) -> Vec<NewsItem> {
    const OPEN: &str = "<a href=\"/newsroom/";
    let mut out: Vec<NewsItem> = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(OPEN) {
        rest = &rest[i + OPEN.len()..];
        let Some(end) = rest.find('"') else { break };
        let parts: Vec<_> = rest[..end].split('/').collect();
        let card = &rest[..rest.find("</a>").unwrap_or(rest.len())];
        let [year, month, slug] = parts[..] else { continue };
        let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(year, 4) || !digits(month, 2) || !plain_slug(slug) {
            continue;
        }
        let title = card.find("<h3").and_then(|h| {
            let s = &card[h..];
            Some(text(s.get(s.find('>')? + 1..s.find("</h3>")?)?))
        });
        let Some(title) = title.filter(|t| !t.is_empty()) else { continue };
        let id = format!("newsroom:{year}/{month}/{slug}");
        if out.iter().any(|n| n.id == id) {
            continue;
        }
        out.push(NewsItem {
            id,
            source: NewsSource::Newsroom,
            title,
            summary: String::new(),
            url: format!("https://about.roblox.com/newsroom/{year}/{month}/{slug}"),
            published: format!("{year}-{month}"),
            version: None,
        });
        if out.len() == PER_SOURCE {
            break;
        }
    }
    out
}

fn text(html: &str) -> String {
    let mut plain = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                plain.push(' ');
            }
            _ if !in_tag => plain.push(c),
            _ => {}
        }
    }
    let mut out = String::with_capacity(plain.len());
    let mut rest = plain.as_str();
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest.find(';').filter(|&e| e <= 10).and_then(|e| entity(&rest[1..e]).map(|c| (c, e)));
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "hellip" => '…',
        "rsquo" => '’',
        "lsquo" => '‘',
        "rdquo" => '”',
        "ldquo" => '“',
        "mdash" => '—',
        "ndash" => '–',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}
