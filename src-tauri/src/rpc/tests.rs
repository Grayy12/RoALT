use super::*;
use crate::model::LaunchTarget;

fn inst(state: InstanceState, place: Option<i64>, started_at: i64) -> Instance {
    Instance {
        id: started_at.to_string(),
        pid: 1,
        state,
        target: LaunchTarget::Place { place_id: place.unwrap_or(1), launch_data: None },
        place_id: place,
        started_at,
        ..Instance::sample()
    }
}

const ICON: &str = "https://tr.rbxcdn.com/blox-fruits.png";

fn name(p: i64) -> Option<(String, Option<String>)> {
    (p == 10).then(|| ("Blox Fruits".into(), Some(ICON.into())))
}

#[test]
fn idles_until_a_client_is_in_a_game() {
    let def = DiscordRpc::default();
    let p = status(&[], &def, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Idling", Some("Managing Roblox alts")));
    let joining = [inst(InstanceState::Joining, None, 1), inst(InstanceState::Exited, Some(10), 2)];
    let p = status(&joining, &def, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Idling", Some("1 alt open")));
}

#[test]
fn shows_the_game_and_the_alt_count() {
    let def = DiscordRpc::default();
    let one = [inst(InstanceState::InGame, Some(10), 1)];
    let p = status(&one, &def, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Playing Blox Fruits", Some("Running 1 alt")));
    let three = [
        inst(InstanceState::InGame, Some(10), 1),
        inst(InstanceState::InGame, Some(10), 2),
        inst(InstanceState::Starting, None, 3),
    ];
    let p = status(&three, &def, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Playing Blox Fruits", Some("Running 3 alts")));
}

#[test]
fn picks_the_busiest_game_then_the_first_launched() {
    let def = DiscordRpc::default();
    let mixed = [
        inst(InstanceState::InGame, Some(20), 1),
        inst(InstanceState::InGame, Some(10), 2),
        inst(InstanceState::InGame, Some(10), 3),
    ];
    let p = status(&mixed, &def, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Playing Blox Fruits", Some("3 alts · 2 games")));
    let tie = [inst(InstanceState::InGame, Some(10), 5), inst(InstanceState::InGame, Some(20), 1)];
    assert_eq!(
        status(&tie, &def, name).unwrap().details,
        "Playing a Roblox game",
        "place 20 started first; its name isn't cached"
    );
}

#[test]
fn respects_custom_rpc_settings() {
    let one = [inst(InstanceState::InGame, Some(10), 1), inst(InstanceState::InGame, Some(10), 2)];
    let hidden = DiscordRpc {
        show_game: false,
        show_count: false,
        show_elapsed: false,
        show_buttons: false,
        ..Default::default()
    };
    let p = status(&one, &hidden, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Playing a Roblox game", None));
    let a = activity(&p, 5_000);
    assert!(a.get("state").is_none() && a.get("timestamps").is_none() && a.get("buttons").is_none());

    let custom = DiscordRpc {
        custom_details: "Grinding {game}".into(),
        custom_state: "{count} accounts active".into(),
        ..Default::default()
    };
    let p = status(&one, &custom, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Grinding Blox Fruits", Some("2 accounts active")));
}

#[test]
fn frames_are_opcode_length_json() {
    let f = frame(FRAME, &json!({ "a": 1 }));
    assert_eq!(&f[..4], &1u32.to_le_bytes());
    assert_eq!(&f[4..8], &7u32.to_le_bytes());
    assert_eq!(&f[8..], br#"{"a":1}"#);
}

#[test]
fn activity_has_both_buttons() {
    let p = status(&[], &DiscordRpc::default(), name).unwrap();
    let a = activity(&p, 5_000);
    assert_eq!(a["timestamps"]["start"], 5);
    assert_eq!(a["buttons"][0]["label"], "Get RoALT");
    assert_eq!(a["buttons"][1]["url"], INVITE);
}

#[test]
fn idle_lines_placeholders_and_hiding_while_idle() {
    let cfg = DiscordRpc {
        custom_details: "{ingame}/{count} in {game}".into(),
        idle_details: "Idling".into(),
        idle_state: "{count} open".into(),
        ..Default::default()
    };
    let idle = [inst(InstanceState::Joining, None, 1)];
    let p = status(&idle, &cfg, name).unwrap();
    assert_eq!((p.details.as_str(), p.state.as_deref()), ("Idling", Some("1 open")));
    let playing = [inst(InstanceState::InGame, Some(10), 1), inst(InstanceState::Joining, None, 2)];
    let p = status(&playing, &cfg, name).unwrap();
    assert_eq!(p.details, "1/2 in Blox Fruits", "the custom line while in a game");
    assert_eq!(p.state.as_deref(), Some("Running 2 alts"), "no custom second line: automatic");
    let hidden = DiscordRpc { only_in_game: true, ..Default::default() };
    assert_eq!(status(&idle, &hidden, name), None, "nothing while idling");
    assert!(status(&playing, &hidden, name).is_some());
}

#[test]
fn picture_verb_status_and_own_buttons() {
    let playing = [inst(InstanceState::InGame, Some(10), 1)];
    let cfg = DiscordRpc {
        activity: RpcActivity::Watching,
        status_text: RpcStatusText::Details,
        image: RpcImage::Game,
        image_text: "{games} game".into(),
        button1_label: "My server".into(),
        button1_url: "https://discord.gg/mine".into(),
        button2_label: "Broken".into(),
        button2_url: "http://insecure".into(),
        ..Default::default()
    };
    let a = activity(&status(&playing, &cfg, name).unwrap(), 5_000);
    assert_eq!((a["type"].as_i64(), a["status_display_type"].as_i64()), (Some(3), Some(2)));
    assert_eq!((a["assets"]["large_image"].as_str(), a["assets"]["large_text"].as_str()), (Some(ICON), Some("1 game")));
    assert_eq!(a["buttons"].as_array().map(Vec::len), Some(1), "a button without an https link is left out");
    assert_eq!(a["buttons"][0]["url"], "https://discord.gg/mine");

    let idle = DiscordRpc { image: RpcImage::Game, ..Default::default() };
    assert_eq!(activity(&status(&[], &idle, name).unwrap(), 0)["assets"]["large_image"], "roalt", "no game: the logo");
    let none = DiscordRpc { image: RpcImage::None, ..Default::default() };
    let a = activity(&status(&[], &none, name).unwrap(), 0);
    assert!(a.get("assets").is_none() && a.get("type").is_none() && a.get("status_display_type").is_none());
    assert!(is_link("https://x.y/a.png") && !is_link("https://x.y/a b.png") && !is_link("javascript:alert(1)"));
}
