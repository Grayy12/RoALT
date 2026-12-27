use super::purchase_lock::money_page;
#[cfg(any(windows, test))]
use super::purchase_lock::{Spend, signs_out, spend_of};
use super::*;

#[test]
fn pages_stay_on_roblox_and_off_create() {
    for (path, want) in [
        ("home", "https://www.roblox.com/home"),
        ("/charts", "https://www.roblox.com/charts"),
        ("search/users?keyword=bob", "https://www.roblox.com/search/users?keyword=bob"),
        ("games/123/x", "https://www.roblox.com/games/123/x"),
    ] {
        assert_eq!(page_url(path).unwrap().as_str(), want, "{path}");
    }
    for bad in ["https://evil.com/", "develop", "create/x", "http://www.roblox.com/home", "javascript:alert(1)"] {
        assert!(page_url(bad).is_err(), "{bad}");
    }
    assert_eq!(
        page_url("//evil.com/x").unwrap().host_str(),
        Some("www.roblox.com"),
        "a scheme-relative path stays on Roblox"
    );
}

#[test]
fn the_purchase_lock_stops_spending_not_free_items() {
    const ME: i64 = 42;
    let spend = |m: &str, url: &str, body: Option<&[u8]>| spend_of(m, &Url::parse(url).unwrap(), body, ME);
    let buy = "https://economy.roblox.com/v1/purchases/products/123";
    assert_eq!(
        spend("POST", buy, Some(br#"{"expectedCurrency":1,"expectedPrice":0,"expectedSellerId":1}"#)),
        Some(Spend::Free)
    );
    assert_eq!(spend("POST", buy, Some(br#"{"expectedCurrency":1,"expectedPrice":75}"#)), Some(Spend::Robux));
    assert_eq!(spend("POST", buy, None), Some(Spend::Robux), "no body read: spending");
    assert_eq!(spend("POST", buy, Some(b"not json")), Some(Spend::Robux));
    let item = "https://apis.roblox.com/marketplace-purchasing/v1/items/abc/purchase-item";
    assert_eq!(spend("POST", item, Some(br#"{"expectedPrice":0}"#)), Some(Spend::Free));
    assert_eq!(spend("POST", item, Some(br#"{"expectedPrice":20}"#)), Some(Spend::Robux));
    assert_eq!(
        spend("POST", "https://economy.roblox.com/v2/user-products/9/purchase", Some(br#"{"expectedPrice":500}"#)),
        Some(Spend::Robux)
    );
    assert_eq!(
        spend("POST", "https://games.roblox.com/v1/games/vip-servers/42", Some(br#"{"name":"x","expectedPrice":100}"#)),
        Some(Spend::Robux)
    );
    let sub = "https://games.roblox.com/v1/vip-servers/7/subscription";
    assert_eq!(spend("PATCH", sub, Some(br#"{"active":true,"price":100}"#)), Some(Spend::Robux));
    assert_eq!(spend("PATCH", sub, Some(br#"{"active":false}"#)), Some(Spend::Free));
    assert_eq!(spend("POST", "https://groups.roblox.com/v1/groups/create", Some(b"--multipart--")), Some(Spend::Robux));
    assert_eq!(
        spend("PATCH", "https://groups.roblox.com/v1/groups/9/name", Some(br#"{"name":"x"}"#)),
        Some(Spend::Robux),
        "a rename costs 100"
    );
    assert_eq!(spend("PATCH", "https://groups.roblox.com/v1/groups/9/description", Some(b"{}")), None);
    assert_eq!(spend("POST", "https://groups.roblox.com/v1/groups/9/payouts", None), Some(Spend::Robux));
    assert_eq!(spend("POST", "https://groups.roblox.com/v1/groups/9/payouts/recurring", None), Some(Spend::Robux));
    assert_eq!(
        spend("POST", "https://auth.roblox.com/v2/username", Some(br#"{"username":"x","password":"y"}"#)),
        Some(Spend::Robux)
    );
    assert_eq!(spend("POST", "https://auth.roblox.com/v1/usernames/validate", Some(b"{}")), None);
    assert_eq!(
        spend("POST", "https://trades.roblox.com/v1/trades/5/accept", None),
        Some(Spend::Robux),
        "what an accept gives isn't in the call"
    );
    let v1 = |mine: i64, theirs: i64| {
        format!(
            r#"{{"offers":[{{"userId":7,"userAssetIds":[],"robux":{theirs}}},{{"userId":{ME},"userAssetIds":[1],"robux":{mine}}}]}}"#
        )
    };
    assert_eq!(
        spend("POST", "https://trades.roblox.com/v1/trades/send", Some(v1(50, 0).as_bytes())),
        Some(Spend::Robux)
    );
    assert_eq!(
        spend("POST", "https://trades.roblox.com/v1/trades/send", Some(v1(0, 50).as_bytes())),
        None,
        "only Robux this account gives"
    );
    assert_eq!(
        spend("POST", "https://trades.roblox.com/v1/trades/5/counter", Some(v1(10, 0).as_bytes())),
        Some(Spend::Robux)
    );
    assert_eq!(
        spend(
            "POST",
            "https://trades.roblox.com/v2/trades/send",
            Some(br#"{"senderOffer":{"robux":0},"recipientOffer":{"robux":99}}"#)
        ),
        None
    );
    assert_eq!(
        spend("POST", "https://trades.roblox.com/v2/trades/send", Some(br#"{"senderOffer":{"robux":5}}"#)),
        Some(Spend::Robux)
    );
    assert_eq!(
        spend("POST", "https://trades.roblox.com/v1/trades/send", Some(b"?")),
        Some(Spend::Robux),
        "unreadable: spending"
    );
    for page in [
        "https://www.roblox.com/upgrades/robux",
        "https://www.roblox.com/premium/membership",
        "https://billing.roblox.com/v1/x",
        "https://apis.roblox.com/payments-gateway/v1/y",
    ] {
        assert_eq!(spend("GET", page, None), Some(Spend::Money), "{page}");
    }
    assert_eq!(
        spend("POST", "https://billing.roblox.com/v1/gamecard/redeem", Some(br#"{"pinCode":"1"}"#)),
        None,
        "a gift card adds, spends nothing"
    );
    assert_eq!(spend("POST", "https://billing.roblox.com/v1/promocodes/redeem", Some(b"{}")), None);
    assert_eq!(
        spend("POST", "https://billing.roblox.com/v1/credit/redeem-robux", Some(b"{}")),
        Some(Spend::Money),
        "credit into Robux spends it"
    );
    assert_eq!(spend("GET", buy, None), None, "only buying spends");
    assert_eq!(spend("POST", "https://friends.roblox.com/v1/users/1/request-friendship", None), None);
    assert_eq!(spend("POST", "https://apis.roblox.com/universes/v1/x", Some(b"{}")), None);
    let u = |s: &str| Url::parse(s).unwrap();
    assert!(
        !money_page(&u("https://www.roblox.com/premiumfeatures")) && !money_page(&u("https://www.roblox.com/catalog"))
    );
    assert!(
        signs_out("POST", &u("https://auth.roblox.com/v2/logout"))
            && signs_out("post", &u("https://auth.roblox.com/v1/logout"))
    );
    assert!(
        !signs_out("GET", &u("https://auth.roblox.com/v2/logout"))
            && !signs_out("POST", &u("https://auth.roblox.com/v2/login"))
    );
}

#[test]
fn path_of_keeps_the_query() {
    assert_eq!(path_of(&Url::parse("https://www.roblox.com/discover?Keyword=obby").unwrap()), "discover?Keyword=obby");
    assert_eq!(path_of(&Url::parse("https://www.roblox.com/home").unwrap()), "home");
}
