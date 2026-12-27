use super::*;
use crate::model::StanceLevel;

#[test]
fn releases() {
    let body = r###"[
            {"tag_name":"v0.10.0","name":"RoALT 0.9.9a","body":"## New\n- Macros","published_at":"2026-11-05T10:00:00Z"},
            {"tag_name":"v0.9.9","name":"","body":null,"published_at":"2026-11-04T10:00:00Z","draft":true},
            {"tag_name":"v0.9.8-rc.1","published_at":"2026-11-03T10:00:00Z"},
            {"tag_name":"v0.9.7","name":"  ","published_at":"2026-11-02T10:00:00Z","prerelease":true},
            {"tag_name":"0.9.6","published_at":"2026-11-01T10:00:00Z"},
            {"tag_name":"v0.9.5","published_at":null},
            {"tag_name":"v0.9.4","name":null,"published_at":"2026-10-30T10:00:00Z"}
        ]"###;
    let items = parse_releases(body).unwrap();
    assert_eq!(items.len(), 2, "drafts, prereleases, odd tags and undated ones are left out");
    assert_eq!(items[0].title, "RoALT 0.10.0", "by the tag, not the release's name");
    assert_eq!(items[0].summary, "## New\n- Macros");
    assert_eq!(items[0].url, "https://github.com/inspectsoftware/RoALT/releases/tag/v0.10.0");
    assert_eq!(items[0].version.as_deref(), Some("0.10.0"));
    assert_eq!(items[1].id, "roalt:0.9.4");
    assert!(parse_releases("<html>").is_none());
}

#[test]
fn devforum() {
    let body = r#"{"topic_list":{"topics":[
            {"id":1,"title":"About the Announcements category","slug":"about-the-announcements-category","created_at":"2021-01-01T08:00:00.000Z","pinned":true},
            {"id":30,"title":"Older","slug":"older","created_at":"2026-11-01T00:00:00.000Z","excerpt":"Hi &amp; bye&hellip;"},
            {"id":40,"title":" Newer ","slug":"newer-one","created_at":"2026-11-04T00:00:00.000Z"},
            {"id":50,"title":"Odd slug","slug":"../../evil","created_at":"2026-10-01T00:00:00.000Z"}
        ]}}"#;
    let items = parse_devforum(body).unwrap();
    assert_eq!(items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["devforum:40", "devforum:30", "devforum:50"]);
    assert_eq!(items[0].title, "Newer");
    assert_eq!(items[0].url, "https://devforum.roblox.com/t/newer-one/40");
    assert_eq!(items[1].summary, "Hi & bye…");
    assert_eq!(items[2].url, "https://devforum.roblox.com/t/topic/50", "a slug that isn't plain is not used");
    assert!(parse_devforum("{}").is_none());
}

#[test]
fn newsroom() {
    let html = r#"<a href="/newsroom/2026/10/the-hollow" class="card"><h4>Community</h4><h3 class="t">The Hollow: New &amp; Spooky</h3></a>
            <a href="/newsroom/2026/10/the-hollow" class="card"><h3>Again</h3></a>
            <a href="/newsroom/2026/9/bad-month" class="card"><h3>Bad</h3></a>
            <a href="/newsroom/2026/09/no-title" class="card"><img src="x"></a>
            <a href="/newsroom/2026/09/Upper" class="card"><h3>Upper</h3></a>
            <a href="/newsroom/2026/09/fine-one" class="card"><h3> Fine <em>one</em> </h3></a>
            <a href="/newsroom/category/x" class="card"><h3>Category</h3></a>"#;
    let items = parse_newsroom(html);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].title, "The Hollow: New & Spooky");
    assert_eq!(items[0].url, "https://about.roblox.com/newsroom/2026/10/the-hollow");
    assert_eq!(items[0].published, "2026-10");
    assert_eq!(items[1].title, "Fine one");
    assert!(parse_newsroom("<html></html>").is_empty());
    assert!(
        parse_newsroom(r#"<a href="/newsroom/2026/09/cut-short"><h3</h3></a>"#).is_empty(),
        "no panic on a broken title"
    );
}

#[test]
fn extras_read_the_sponsor_and_supporters() {
    let e = parse_extras(
        r#"{"sponsor":{"name":" Example  Host ","text":"Cloud PCs\nfor more alts.","url":"https://evil.example"},"supporters":["nova"," kit ","",7,"a\u0007b"]}"#,
    );
    assert_eq!(
        e.sponsor,
        Some(Sponsor { name: "Example Host".into(), text: "Cloud PCs for more alts.".into() }),
        "one line each; a link in the file is not read"
    );
    assert_eq!(
        e.supporters,
        ["nova", "kit", "ab"],
        "empty names and non-text are left out, control characters dropped"
    );
}

#[test]
fn extras_without_a_sponsor() {
    assert_eq!(parse_extras(r#"{"sponsor":null,"supporters":[]}"#), Extras::default());
    assert_eq!(parse_extras(r#"{"sponsor":{"name":"No text"}}"#), Extras::default(), "half a sponsor is none");
    assert_eq!(parse_extras(r#"{"sponsor":"x","supporters":"y"}"#), Extras::default(), "wrong types");
    assert_eq!(parse_extras("<html>404</html>"), Extras::default());
    assert_eq!(parse_extras("[]"), Extras::default());
}

#[test]
fn extras_are_cut_to_their_limits() {
    let long = "x".repeat(500);
    let names = vec![format!("\"{long}\""); 300].join(",");
    let e = parse_extras(&format!(r#"{{"sponsor":{{"name":"{long}","text":"{long}"}},"supporters":[{names}]}}"#));
    let s = e.sponsor.unwrap();
    assert_eq!((s.name.len(), s.text.len()), (MAX_SPONSOR_NAME, MAX_SPONSOR_TEXT));
    assert_eq!(e.supporters.len(), MAX_SUPPORTERS);
    assert!(e.supporters.iter().all(|n| n.len() == MAX_SUPPORTER_NAME));
}

#[test]
fn extras_read_stances() {
    let e = parse_extras(
        r#"{"stances":{
                "multi":{"level":"yourCall","url":"https://devforum.roblox.com/t/x/1","changed":"2026-12-01"},
                "mods":{"level":"allowed","url":"http://devforum.roblox.com/t/x/1","changed":"2026-12-1"},
                "antiAfk":{"level":"tolerated","url":"https://evil.example/x"},
                "bandwidth":{"level":"banned"},
                "customFlags":{"url":"https://github.com/x"},
                "other":{"level":"allowed"}
            }}"#,
    );
    let s =
        |l, u: Option<&str>, c: Option<&str>| Stance { level: l, url: u.map(Into::into), changed: c.map(Into::into) };
    assert_eq!(
        e.stances.get("multi"),
        Some(&s(StanceLevel::YourCall, Some("https://devforum.roblox.com/t/x/1"), Some("2026-12-01")))
    );
    assert_eq!(e.stances.get("mods"), Some(&s(StanceLevel::Allowed, None, None)), "not https, not a full date");
    assert_eq!(e.stances.get("antiAfk"), Some(&s(StanceLevel::Tolerated, None, None)), "a host off the list");
    assert_eq!(
        e.stances.keys().collect::<Vec<_>>(),
        ["antiAfk", "mods", "multi"],
        "unknown levels and keys, and no level, are dropped"
    );
    assert!(parse_extras(r#"{"supporters":["nova"]}"#).stances.is_empty());
}

#[tokio::test]
#[ignore]
async fn live() {
    let news = fetch().await;
    for i in &news.items {
        println!("{:?} {} | {} | {}", i.source, i.published, i.title, i.url);
    }
    assert!(news.failed.is_empty(), "failed: {:?}", news.failed);
}

#[test]
fn plain_text() {
    assert_eq!(text("a&nbsp;b &#39;c&#x27; &bogus; & d"), "a b 'c' &bogus; & d");
    assert_eq!(text("<p>Hi</p><p>there</p>"), "Hi there");
    assert_eq!(text("&#xFFFFFFFF;"), "&#xFFFFFFFF;");
}
