use super::admission::{AddressLevel, SLOTS_PER_CONNECTION, ip_bucket, network_of, v6_prefix_48};
use super::config::parse_version;
use super::outbox::{CONTROL_ALLOWANCE, Inbox, MESSAGE_OVERHEAD, RANK_REFRESH};
use super::pairing::{PAIR_RATE_MAX_V6_48, extend_pair_room, open_pair_room, sanitize_manual_code, sanitize_pair_id};
use super::protocol::{ClientMsg, ServerMsg};
use super::rate_limit::{inflow_charge, inflow_wait};
use super::server::origin_allowed;
use super::subscriptions::{MAX_REFUSALS, note_refusal, parse_subscriptions};
use super::*;
use axum::extract::ws::Message;
use axum::http::{HeaderMap, StatusCode};
use futures_util::FutureExt;
use serde_json::json;

#[test]
fn ipv6_is_bucketed_by_slash_64() {
    let a: IpAddr = "2a02:4780:c:5355::1".parse().unwrap();
    let b: IpAddr = "2a02:4780:c:5355:ffff:1:2:3".parse().unwrap();
    let c: IpAddr = "2a02:4780:c:5356::1".parse().unwrap();
    assert_eq!(ip_bucket(a), ip_bucket(b));
    assert_ne!(ip_bucket(a), ip_bucket(c));
    let mapped: IpAddr = "::ffff:203.0.113.7".parse().unwrap();
    assert_eq!(ip_bucket(mapped), "203.0.113.7".parse::<IpAddr>().unwrap());
}

#[test]
fn origin_allow_list() {
    assert!(origin_allowed("https://remote.roalt.dev"));
    assert!(origin_allowed("http://localhost:5175"));
    assert!(origin_allowed("https://127.0.0.1:8443"));
    assert!(origin_allowed("http://localhost"));
    assert!(!origin_allowed("https://roalt.dev"));
    assert!(!origin_allowed("https://remote.roalt.dev.evil.com"));
    assert!(!origin_allowed("http://localhost.evil.com"));
    assert!(!origin_allowed("http://localhost:"));
    assert!(!origin_allowed("http://localhost:80@evil.com"));
    assert!(!origin_allowed("null"));
    assert!(!origin_allowed("http://remote.roalt.dev"));
}

#[test]
fn x_real_ip_trusted_only_from_proxy() {
    let mut headers = HeaderMap::new();
    headers.insert("x-real-ip", "198.51.100.9".parse().unwrap());
    let proxy: IpAddr = "172.31.88.1".parse().unwrap();
    let stranger: IpAddr = "203.0.113.5".parse().unwrap();
    let client: IpAddr = "198.51.100.9".parse().unwrap();

    let state = RelayState::with_config(RelayConfig { trusted_proxies: vec![proxy], ..RelayConfig::default() });
    assert_eq!(state.client_ip("127.0.0.1".parse().unwrap(), &headers), client);
    assert_eq!(state.client_ip("::ffff:127.0.0.1".parse().unwrap(), &headers), client);
    assert_eq!(state.client_ip(proxy, &headers), client);
    assert_eq!(state.client_ip(stranger, &headers), stranger);
    assert_eq!(state.client_ip(stranger, &HeaderMap::new()), stranger);
}

#[test]
fn token_bucket_refills_and_caps() {
    let limit = RateLimit { bytes_per_sec: 100.0, burst_bytes: 200.0, msgs_per_sec: 10.0, burst_msgs: 2.0 };
    let mut bucket = Bucket::new(limit);
    let t0 = bucket.last;
    assert!(bucket.take_at(150, t0));
    assert!(!bucket.take_at(100, t0));
    assert!(bucket.take_at(50, t0));
    assert!(!bucket.take_at(1, t0));
    assert!(bucket.take_at(100, t0 + Duration::from_secs(1)));
    assert!(bucket.take_at(500, t0 + Duration::from_secs(60)), "a message over the burst costs the whole burst");
    assert!(!bucket.take_at(1, t0 + Duration::from_secs(60)));
}

#[test]
fn token_bucket_says_how_long_to_wait() {
    let limit = RateLimit { bytes_per_sec: 100.0, burst_bytes: 200.0, msgs_per_sec: 10.0, burst_msgs: 1.0 };
    let mut bucket = Bucket::new(limit);
    let t0 = bucket.last;
    assert_eq!(bucket.wait_at(50, t0), Duration::ZERO);
    assert!(bucket.take_at(50, t0));
    assert_eq!(bucket.wait_at(50, t0), Duration::from_millis(100));
    assert!(bucket.take_at(150, t0 + Duration::from_millis(100)));
    assert_eq!(bucket.wait_at(100, t0 + Duration::from_millis(100)), Duration::from_millis(900));
    assert_eq!(bucket.wait_at(1, t0 + Duration::from_secs(5)), Duration::ZERO);
}

#[test]
fn pair_ids_and_manual_codes_never_overlap() {
    assert_eq!(sanitize_pair_id(" 0123456789ABCDEF "), Some("0123456789abcdef".into()));
    assert_eq!(sanitize_pair_id("abcd-2345"), None);
    assert_eq!(sanitize_pair_id("abcd2345"), None);
    assert_eq!(sanitize_pair_id("pair-victim-0001"), None);
    assert_eq!(sanitize_manual_code("abcd-2345"), Some("ABCD2345".into()));
    assert!(sanitize_manual_code("0123456789abcdef").is_none());
}

#[test]
fn app_versions_parse() {
    assert_eq!(parse_version("1.4.0"), Some((1, 4, 0)));
    assert_eq!(parse_version("1.10.2-beta.1"), Some((1, 10, 2)));
    assert!(parse_version("1.4").is_none() && parse_version("1.4.0.1").is_none() && parse_version("x").is_none());
    assert!(parse_version("1.3.11") < parse_version("1.4.0"));
}

#[test]
fn subscribe_items_parse_individually() {
    let good = Uuid::new_v4();
    let items = vec![
        serde_json::json!({ "pcId": "not-a-uuid", "deviceId": Uuid::new_v4(), "roomToken": "t" }),
        serde_json::json!({ "pcId": Uuid::new_v4(), "deviceId": Uuid::new_v4(), "roomToken": 5 }),
        serde_json::json!({ "deviceId": Uuid::new_v4(), "roomToken": "t" }),
        serde_json::json!({ "pcId": good, "deviceId": Uuid::new_v4(), "roomToken": "t" }),
    ];
    let (order, subs, refused) = parse_subscriptions(items);
    assert_eq!(order, [good]);
    assert_eq!(subs.len(), 1);
    assert!(subs.contains_key(&good));
    assert!(refused.is_empty());
}

#[test]
fn peers_streams_take_turns_and_keep_their_own_order() {
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let mut streams = Streams::default();
    for n in 1..=3 {
        assert!(streams.push(a, ("a", n), 1));
    }
    assert!(streams.push(b, ("b", 1), 1));
    let order: Vec<_> = std::iter::from_fn(|| streams.pop().map(|(_, item)| item)).collect();
    assert_eq!(order, [("a", 1), ("b", 1), ("a", 2), ("a", 3)]);
    streams.close();
    assert!(!streams.push(a, ("a", 4), 1));
    assert!(streams.pop().is_none());
}

fn detached(groups: Vec<Arc<Group>>) -> Arc<Seat> {
    Arc::new(Seat { connections: Arc::default(), groups, released: AtomicBool::new(true) })
}

fn group(state: &RelayState) -> Arc<Group> {
    let level =
        AddressLevel { key: (IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 0), max_conns: usize::MAX, rate_scale: 1.0 };
    Arc::new(state.new_group(&level))
}

fn outbox(state: &RelayState, groups: Vec<Arc<Group>>) -> (Outbox, Inbox) {
    Outbox::new(state, detached(groups))
}

fn frame() -> Message {
    Message::Binary(vec![0u8; 500 - MESSAGE_OVERHEAD].into())
}

fn queued(out: &Outbox) -> usize {
    out.lanes.meter.socket.load(Ordering::Acquire)
}

#[tokio::test]
async fn a_flooding_peer_delays_another_by_one_frame_at_most() {
    let state = RelayState::new();
    let (out, mut inbox) = outbox(&state, Vec::new());
    let (flood, quiet) = (Uuid::new_v4(), Uuid::new_v4());
    let frame = |n: u8| Message::Binary(vec![n; 8].into());
    for _ in 0..20 {
        assert!(out.routed(flood, frame(1)));
    }
    assert!(out.routed(quiet, frame(2)));
    out.json(&ServerMsg::Pong);
    let mut first = Vec::new();
    for _ in 0..3 {
        first.push(inbox.next().await.unwrap().0);
    }
    assert!(matches!(&first[0], Message::Text(_)), "the socket's own messages go first");
    assert_eq!(first[1], frame(1));
    assert_eq!(first[2], frame(2));
}

#[test]
fn connection_buckets_outlive_the_last_socket() {
    let config = RelayConfig {
        connect_rate: RateLimit {
            bytes_per_sec: f64::MAX,
            burst_bytes: f64::MAX,
            msgs_per_sec: 0.001,
            burst_msgs: 2.0,
        },
        ..RelayConfig::default()
    };
    let state = RelayState::with_config(config);
    let ip: IpAddr = "203.0.113.9".parse().unwrap();
    drop(state.admit(ip).unwrap());
    drop(state.admit(ip).unwrap());
    assert_eq!(state.admit(ip).err(), Some(StatusCode::TOO_MANY_REQUESTS), "reconnecting must not refill the bucket");
    state.sweep_expired();
    assert_eq!(state.admit(ip).err(), Some(StatusCode::TOO_MANY_REQUESTS));
}

#[test]
fn pairing_guesses_are_also_counted_per_v6_48() {
    let state = RelayState::new();
    let prefix = v6_prefix_48("2001:db8:1::1".parse().unwrap());
    let tries = (0..PAIR_RATE_MAX_V6_48 + 5)
        .filter(|i| {
            let ip: IpAddr = format!("2001:db8:1:{i:x}::1").parse().unwrap();
            state.check_pair_rate(ip_bucket(ip), prefix)
        })
        .count();
    assert_eq!(tries, PAIR_RATE_MAX_V6_48 as usize);
}

#[test]
fn outbox_enforces_socket_and_global_budgets() {
    let state = RelayState::with_config(RelayConfig {
        socket_queue_budget: 1000,
        global_queue_budget: 1800,
        ..RelayConfig::default()
    });
    let shared = group(&state);
    let (a, rx_a) = outbox(&state, vec![shared.clone()]);
    let (b, _rx_b) = outbox(&state, vec![shared.clone()]);
    let (c, _rx_c) = outbox(&state, vec![group(&state)]);
    let reply = || Message::Binary(vec![0u8; 400 - MESSAGE_OVERHEAD].into());

    assert!(a.push(reply(), None));
    assert!(a.push(reply(), None));
    assert!(!a.push(reply(), None), "its socket is full");
    assert!(b.push(reply(), None));
    assert!(b.push(reply(), None));
    assert!(!c.push(reply(), None), "the relay is full");
    assert_eq!(state.queued_bytes(), 1600);
    assert_eq!(shared.queued.load(Ordering::Acquire), 1600);
    drop(rx_a);
    assert_eq!(state.queued_bytes(), 800);
    assert_eq!(shared.queued.load(Ordering::Acquire), 800);
    assert_eq!(queued(&c), 0);
}

#[tokio::test]
async fn a_full_relay_sheds_the_largest_group_and_never_a_smaller_one() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 3000, ..RelayConfig::default() });
    let (flooder, _rx_flooder) = outbox(&state, vec![group(&state)]);
    let (honest, _rx_honest) = outbox(&state, vec![group(&state)]);
    let peer = Uuid::new_v4();

    for _ in 0..6 {
        assert!(flooder.routed(peer, frame()));
    }
    flooder.about(peer, &ServerMsg::PcOffline { pc_id: peer });
    assert!(!flooder.routed(peer, frame()), "the largest group only hurts itself");
    assert!(honest.routed(peer, frame()), "a smaller group sheds the largest");
    assert_eq!(queued(&flooder), 1000, "only the oldest frames go, a few times what the push needs");
    assert!(!flooder.lanes.killed.load(Ordering::Acquire));
    let kept: Vec<bool> =
        flooder.lanes.streams().queues[&peer].items.iter().map(|(_, (m, _))| matches!(m, Message::Text(_))).collect();
    assert_eq!(kept, [false, false, true], "the newest frames and relay messages about a peer are kept");
}

#[tokio::test]
async fn a_shed_socket_loses_frames_of_its_largest_stream_first() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 3000, ..RelayConfig::default() });
    let (victim, _rx_victim) = outbox(&state, vec![group(&state)]);
    let (pusher, _rx_pusher) = outbox(&state, vec![group(&state)]);
    let (flooding, quiet) = (Uuid::new_v4(), Uuid::new_v4());
    for _ in 0..5 {
        assert!(victim.routed(flooding, frame()));
    }
    assert!(victim.routed(quiet, frame()));
    assert!(pusher.routed(Uuid::new_v4(), frame()));
    let streams = victim.lanes.streams();
    assert_eq!(streams.queues[&flooding].items.len(), 1);
    assert_eq!(streams.queues[&quiet].items.len(), 1, "another peer's frames are kept");
    assert_eq!(victim.lanes.sheddable.load(Ordering::Acquire), 1000);
}

#[tokio::test]
async fn a_socket_with_nothing_to_shed_is_skipped_not_closed() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 2000, ..RelayConfig::default() });
    let (stuck, _rx_stuck) = outbox(&state, vec![group(&state)]);
    let (honest, _rx_honest) = outbox(&state, vec![group(&state)]);
    for _ in 0..4 {
        assert!(stuck.push(frame(), None));
    }
    assert!(!honest.routed(Uuid::new_v4(), frame()));
    assert!(!stuck.lanes.killed.load(Ordering::Acquire));
    assert_eq!(state.queued_bytes(), 2000);
}

#[tokio::test]
async fn a_push_over_its_own_socket_budget_sheds_nobody_else() {
    let state = RelayState::with_config(RelayConfig {
        socket_queue_budget: 1000,
        global_queue_budget: 3000,
        ..RelayConfig::default()
    });
    let (victim, _rx_victim) = outbox(&state, vec![group(&state)]);
    let (other, _rx_other) = outbox(&state, vec![group(&state)]);
    let (pusher, _rx_pusher) = outbox(&state, vec![group(&state)]);
    let peer = Uuid::new_v4();
    for out in [&victim, &other] {
        assert!(out.routed(Uuid::new_v4(), frame()));
        assert!(out.routed(Uuid::new_v4(), frame()));
    }
    assert!(pusher.routed(peer, frame()));
    assert!(pusher.routed(peer, frame()));
    assert_eq!(state.queued_bytes(), 3000);
    assert!(!pusher.routed(peer, frame()), "its socket is full of its own stream");
    assert_eq!((queued(&victim), queued(&other)), (1000, 1000), "nobody was shed for a push that failed anyway");
}

#[tokio::test]
async fn a_socket_full_of_heavy_pcs_still_takes_another_pcs_frame() {
    let state = RelayState::with_config(RelayConfig { socket_queue_budget: 8 * 1000, ..RelayConfig::default() });
    let (viewer, _rx) = outbox(&state, vec![group(&state)]);
    let sized = |cost: usize| Message::Binary(vec![0u8; cost - MESSAGE_OVERHEAD].into());
    let heavy: Vec<Uuid> = (0..8).map(|_| Uuid::new_v4()).collect();
    for pc in &heavy {
        assert!(viewer.routed(*pc, sized(1000)));
    }
    assert!(!viewer.routed(heavy[0], sized(500)), "a heavy PC over the socket budget only drops its own frame");
    let quiet = Uuid::new_v4();
    assert!(viewer.routed(quiet, sized(500)), "a light PC's frame gets in");
    assert_eq!(viewer.lanes.streams().queues[&quiet].items.len(), 1);
    assert_eq!(viewer.lanes.streams().queues.len(), 8, "the oldest frame of one heavy PC made room");
    assert_eq!(queued(&viewer), 7500);
}

type Socket = (ConnGuard, Outbox, Inbox);

fn socket_from(state: &RelayState, ip: &str) -> Socket {
    let guard = state.admit(ip.parse().unwrap()).unwrap();
    let (out, rx) = Outbox::new(state, guard.seat.clone());
    (guard, out, rx)
}

fn fill(socket: &Socket, frames: usize) {
    for _ in 0..frames {
        assert!(socket.1.routed(Uuid::new_v4(), frame()));
    }
}

fn held(socket: &Socket) -> usize {
    queued(&socket.1)
}

#[tokio::test]
async fn frames_being_written_do_not_pin_the_relay_budget() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 4000, ..RelayConfig::default() });
    let mut writing = Vec::new();
    let mut slow = Vec::new();
    for net in 0..8 {
        let mut socket = socket_from(&state, &format!("198.51.{net}.1"));
        fill(&socket, 1);
        writing.push(socket.2.next().await.unwrap().0);
        slow.push(socket);
    }
    assert_eq!(state.queued_bytes(), 0, "a frame handed to the socket no longer holds the relay budget");
    let honest = socket_from(&state, "192.0.2.9");
    fill(&honest, 1);
    assert_eq!(writing.len(), 8);
}

#[tokio::test]
async fn a_neighbour_of_a_prefix_filling_the_relay_still_gets_its_frames() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 6000, ..RelayConfig::default() });
    let neighbour = socket_from(&state, "203.0.113.50");
    let attackers: Vec<Socket> = ["203.0.113.1", "203.0.113.2", "198.51.100.1", "198.51.100.2"]
        .iter()
        .map(|ip| socket_from(&state, ip))
        .collect();
    attackers.iter().for_each(|a| fill(a, 3));
    assert_eq!(state.queued_bytes(), 6000);
    fill(&neighbour, 1);
    let outsider = socket_from(&state, "192.0.2.9");
    fill(&outsider, 1);
    assert_eq!(attackers.iter().map(held).sum::<usize>(), 4500);
}

#[tokio::test]
async fn inside_a_prefix_the_largest_tenant_is_shed_not_the_largest_socket() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 4000, ..RelayConfig::default() });
    let honest = socket_from(&state, "2001:db8:1::1");
    fill(&honest, 2);
    let tenant: Vec<Socket> = (0..6).map(|i| socket_from(&state, &format!("2001:db8:9:{i:x}::1"))).collect();
    tenant.iter().for_each(|s| fill(s, 1));
    assert_eq!(state.queued_bytes(), 4000);
    fill(&honest, 1);
    assert_eq!(held(&honest), 1500);
    assert_eq!(tenant.iter().map(held).sum::<usize>(), 2500, "the /48 holding most pays, though its sockets are small");
}

#[tokio::test]
async fn inside_a_carrier_prefix_the_largest_customer_is_shed_not_its_neighbours() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 9000, ..RelayConfig::default() });
    let honest: Vec<Socket> = (1..=3).map(|site| socket_from(&state, &format!("2001:db8:{site:x}::1"))).collect();
    honest.iter().for_each(|s| fill(s, 4));
    let attacker = socket_from(&state, "2001:db8:9::1");
    fill(&attacker, 6);
    assert_eq!(state.queued_bytes(), 9000);

    assert!(!attacker.1.routed(Uuid::new_v4(), frame()), "the largest customer only hurts itself");
    assert!(honest.iter().all(|s| held(s) == 2000));

    let newcomer = socket_from(&state, "203.0.113.9");
    fill(&newcomer, 1);
    assert_eq!(held(&attacker), 1000, "the carrier's largest customer is shed");
    assert!(honest.iter().all(|s| held(s) == 2000));
}

#[tokio::test]
async fn many_small_addresses_in_one_prefix_are_weighed_as_that_prefix() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 10_000, ..RelayConfig::default() });
    let sybils: Vec<Socket> = (0..16).map(|i| socket_from(&state, &format!("2001:db8:a:{i:x}::1"))).collect();
    sybils.iter().for_each(|s| fill(s, 1));
    let honest = socket_from(&state, "2001:db9:1::1");
    fill(&honest, 4);
    assert_eq!(state.queued_bytes(), 10_000);

    let sybil_viewer = socket_from(&state, "2001:db8:a:99::1");
    fill(&sybil_viewer, 1);
    assert_eq!(held(&honest), 2000, "the prefix filling the relay pays for its own frames");
    assert_eq!(sybils.iter().filter(|s| held(s) == 0).count(), 1);

    let honest_viewer = socket_from(&state, "2001:db9:2::1");
    fill(&honest_viewer, 1);
    assert_eq!(held(&honest), 2000);
    let sybil_side = sybils.iter().chain([&sybil_viewer]);
    assert_eq!(sybil_side.map(held).sum::<usize>(), 7500, "a smaller prefix sheds the larger one");
}

#[tokio::test]
async fn a_frame_bigger_than_any_one_victims_backlog_still_gets_room() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 16 * 500, ..RelayConfig::default() });
    let attackers: Vec<Socket> = (1..=16).map(|i| socket_from(&state, &format!("203.0.113.{i}"))).collect();
    attackers.iter().for_each(|a| fill(a, 1));
    let mut honest = socket_from(&state, "192.0.2.9");
    let (peer, big) = (Uuid::new_v4(), Message::Binary(vec![0u8; 2000 - MESSAGE_OVERHEAD].into()));
    let mut delivered = 0;
    for _ in 0..50 {
        if honest.1.routed(peer, big.clone()) {
            delivered += 1;
            honest.2.next().await;
        }
        for a in &attackers {
            let _ = a.1.routed(peer, frame());
        }
    }
    assert_eq!(delivered, 50, "a prefix filling the relay in small pieces is still shed for a bigger frame");
}

#[tokio::test]
async fn a_socket_that_was_empty_when_the_ranking_was_built_is_shed_once_it_is_refreshed() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 1000, ..RelayConfig::default() });
    let attacker = socket_from(&state, "203.0.113.1");
    let honest = socket_from(&state, "192.0.2.9");
    let _ = state.shedder.ranked(false);
    fill(&attacker, 2);
    std::thread::sleep(RANK_REFRESH * 2);
    assert!(
        honest.1.routed(Uuid::new_v4(), frame()),
        "a backlog that grew after the last ranking is shed after the next one"
    );
}

#[tokio::test]
async fn the_shed_ranking_holds_only_sockets_with_queued_frames() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 1000, ..RelayConfig::default() });
    let idle: Vec<Socket> = (1..=32).map(|i| socket_from(&state, &format!("198.51.100.{i}"))).collect();
    idle[0].1.payload(&ServerMsg::PairMsg { pair_id: "00000000000000a1", data: "x" });
    let attacker = socket_from(&state, "203.0.113.1");
    fill(&attacker, 2);
    assert_eq!(state.shedder.ranked(false).len(), 1, "idle sockets and unsheddable payloads are never sorted");
    let honest = socket_from(&state, "192.0.2.9");
    assert!(honest.1.routed(Uuid::new_v4(), frame()));
}

#[tokio::test]
async fn a_push_that_no_victim_set_can_cover_sheds_nobody() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 2000, ..RelayConfig::default() });
    let attackers: Vec<Socket> = (1..=4).map(|i| socket_from(&state, &format!("203.0.113.{i}"))).collect();
    attackers.iter().for_each(|a| fill(a, 1));
    let honest = socket_from(&state, "192.0.2.9");
    assert!(!honest.1.routed(Uuid::new_v4(), Message::Binary(vec![0u8; 4000].into())));
    assert_eq!(attackers.iter().map(held).sum::<usize>(), 2000, "nothing was thrown away for a frame that can't fit");
}

#[test]
fn only_messages_that_can_change_a_sockets_purpose_recheck_it() {
    let parse = |raw: &str| serde_json::from_str::<ClientMsg>(raw).unwrap();
    assert!(!parse(r#"{"t":"ping"}"#).may_change_purpose());
    assert!(!parse(r#"{"t":"kick_viewer","viewerId":"00000000-0000-0000-0000-000000000001"}"#).may_change_purpose());
    assert!(parse(r#"{"t":"subscribe","pcs":[]}"#).may_change_purpose());
}

fn conn_on(state: &RelayState, socket: &Socket) -> Conn {
    Conn {
        id: Uuid::new_v4(),
        role: Role::Unregistered,
        outbox: socket.1.clone(),
        ip: socket.0.ip,
        prefix: socket.0.prefix,
        net: socket.0.net,
        bucket: Bucket::new(state.config.viewer_rate),
        groups: socket.0.seat.groups.clone(),
        control: Bucket::new(state.config.control_rate),
        last_rate_err: None,
        misroutes: (Instant::now(), 0),
        open_pair: None,
        joined_rooms: HashSet::new(),
        paid_until: None,
        tier: None,
        said_off: false,
    }
}

fn rechecked(socket: &Socket) -> bool {
    socket.1.lanes.purpose.notified().now_or_never().is_some()
}

#[test]
fn dropped_or_empty_control_messages_do_not_recheck_purpose() {
    let state = RelayState::new();
    let socket = socket_from(&state, "192.0.2.1");
    let mut conn = conn_on(&state, &socket);
    let rechecks = (0..20)
        .filter(|_| {
            conn.on_text(&state, r#"{"t":"subscribe","pcs":[],"proto":2}"#);
            rechecked(&socket)
        })
        .count();
    assert!(rechecks <= 10, "only the subscribes the control budget lets through recheck, not {rechecks}");
    conn.on_text(&state, &json!({ "t": "unsubscribe", "pcId": Uuid::new_v4() }).to_string());
    assert!(!rechecked(&socket), "unsubscribing from a PC it never subscribed to changes nothing");
}

#[test]
fn only_a_registration_or_closing_the_pcs_own_room_rechecks_purpose() {
    let state = RelayState::new();
    let close = r#"{"t":"pair_close","pairId":"0123456789abcdef0123456789abcdef"}"#;
    let secret = "ab".repeat(32);
    let hello = json!({ "t": "pc_hello", "pcId": pc_id_for_secret_hash(&secret), "pcSecretHash": secret, "proto": 2 })
        .to_string();

    let viewer = socket_from(&state, "192.0.2.1");
    let mut conn = conn_on(&state, &viewer);
    conn.on_text(&state, r#"{"t":"subscribe","pcs":[],"proto":2}"#);
    let _ = rechecked(&viewer);
    let rechecks = (0..200)
        .filter(|i| {
            conn.on_text(&state, if i % 2 == 0 { close } else { &hello });
            rechecked(&viewer)
        })
        .count();
    assert_eq!(rechecks, 0, "a viewer's pair_close and pc_hello change nothing");

    let pc = socket_from(&state, "192.0.2.2");
    let mut conn = conn_on(&state, &pc);
    conn.on_text(&state, &hello);
    assert!(rechecked(&pc), "registering gives the PC its first purpose check");
    conn.on_text(&state, &hello);
    conn.on_text(&state, close);
    assert!(!rechecked(&pc), "a repeat hello and closing a room it doesn't hold change nothing");
    conn.on_text(&state, r#"{"t":"pair_open","pairId":"0123456789abcdef0123456789abcdef"}"#);
    let _ = rechecked(&pc);
    conn.on_text(&state, close);
    assert!(rechecked(&pc), "closing its own room can end its purpose");
}

#[test]
fn slow_readers_spamming_pings_hold_none_of_the_relay_budget() {
    let budget = 1024 * 1024;
    let state = RelayState::with_config(RelayConfig {
        socket_queue_budget: budget,
        global_queue_budget: budget,
        ..RelayConfig::default()
    });
    let readers: Vec<Socket> = (0..16).map(|net| socket_from(&state, &format!("198.51.{net}.1"))).collect();
    for reader in &readers {
        let mut conn = conn_on(&state, reader);
        for _ in 0..10_000 {
            conn.on_text(&state, r#"{"t":"ping"}"#);
        }
        assert!(reader.1.lanes.meter.control.load(Ordering::Acquire) <= CONTROL_ALLOWANCE);
    }
    assert_eq!(state.queued_bytes(), 0);
    let honest = socket_from(&state, "192.0.2.9");
    fill(&honest, budget / 500);
    assert_eq!(state.queued_bytes(), budget / 500 * 500, "an honest reader still gets the whole relay budget");
}

#[test]
fn refusals_are_remembered_for_a_bounded_number_of_pcs() {
    let state = RelayState::new();
    let viewer_id = Uuid::new_v4();
    let (out, _rx) = outbox(&state, Vec::new());
    state
        .viewers
        .insert(viewer_id, ViewerEntry { outbox: out, subscriptions: HashMap::new(), refused_since: HashMap::new() });
    for _ in 0..MAX_REFUSALS {
        assert_eq!(note_refusal(&state, Uuid::new_v4(), viewer_id), Duration::ZERO);
    }
    assert_eq!(
        note_refusal(&state, Uuid::new_v4(), viewer_id),
        Duration::MAX,
        "past the cap a refused PC isn't waited on"
    );
    assert_eq!(state.viewers.get(&viewer_id).unwrap().refused_since.len(), MAX_REFUSALS);
}

#[tokio::test]
async fn the_shed_ranking_is_shared_and_rebuilt_at_most_once_per_interval() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 8000, ..RelayConfig::default() });
    let sockets: Vec<Socket> = (0..16).map(|i| socket_from(&state, &format!("198.51.{i}.1"))).collect();
    sockets.iter().for_each(|s| fill(s, 1));
    let first = state.shedder.ranked(false);
    for socket in &sockets {
        let _ = socket.1.routed(Uuid::new_v4(), frame());
    }
    assert!(Arc::ptr_eq(&first, &state.shedder.ranked(false)), "pushes share one ranking");
    std::thread::sleep(RANK_REFRESH * 2);
    assert!(!Arc::ptr_eq(&first, &state.shedder.ranked(false)));
}

#[tokio::test]
async fn relay_messages_never_take_room_from_routed_frames() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 2000, ..RelayConfig::default() });
    let (flooder, _rx_flooder) = outbox(&state, vec![group(&state)]);
    let (honest, _rx_honest) = outbox(&state, vec![group(&state)]);
    let data = "x".repeat(MAX_PAIR_DATA);
    for _ in 0..CONTROL_ALLOWANCE / MAX_PAIR_DATA + 2 {
        flooder.payload(&ServerMsg::PairMsg { pair_id: "00000000000000a1", data: &data });
    }
    assert!(flooder.lanes.meter.control.load(Ordering::Acquire) <= CONTROL_ALLOWANCE);
    assert!(state.control_bytes() > CONTROL_ALLOWANCE / 2);
    assert_eq!(state.queued_bytes(), 0);
    assert!(
        flooder.lanes.meter.groups[0].queued.load(Ordering::Acquire) > 0,
        "a client's payload counts for its receiver's address"
    );
    for _ in 0..4 {
        assert!(honest.routed(Uuid::new_v4(), frame()));
    }
    assert_eq!(queued(&honest), 2000);
}

#[test]
fn a_light_address_is_not_held_up_by_heavy_neighbours_in_its_prefix() {
    let rate = RateLimit { bytes_per_sec: 1000.0, burst_bytes: 1000.0, msgs_per_sec: 1e9, burst_msgs: 1e9 };
    let state = RelayState::with_config(RelayConfig { ip_rate: rate, ..RelayConfig::default() });
    let heavy: Vec<ConnGuard> =
        (1..=8).map(|site| state.admit(format!("2001:db8:{site:x}::1").parse().unwrap()).unwrap()).collect();
    let light = state.admit("2001:db8:ff::1".parse().unwrap()).unwrap();
    let heavy_neighbour = state.admit("2001:db8:1:5::1".parse().unwrap()).unwrap();
    let now = Instant::now();
    for guard in &heavy {
        assert_eq!(inflow_wait(&guard.seat.groups, 1000, now), Duration::ZERO);
        inflow_charge(&guard.seat.groups, 1000, now);
    }
    assert!(inflow_wait(&heavy_neighbour.seat.groups, 500, now) > Duration::ZERO, "a heavy site waits on its /32");
    assert_eq!(inflow_wait(&light.seat.groups, 500, now), Duration::ZERO, "a light one does not");
}

#[tokio::test]
async fn relay_messages_have_their_own_allowance_per_socket() {
    let state = RelayState::with_config(RelayConfig { global_queue_budget: 2000, ..RelayConfig::default() });
    let (filler, _rx_filler) = outbox(&state, vec![group(&state)]);
    let (flooder, _rx_flooder) = outbox(&state, vec![group(&state)]);
    let (honest, _rx_honest) = outbox(&state, vec![group(&state)]);
    for _ in 0..4 {
        assert!(filler.routed(Uuid::new_v4(), frame()));
    }
    let peer = Uuid::new_v4();
    for _ in 0..CONTROL_ALLOWANCE / 100 {
        flooder.about(peer, &ServerMsg::PcOffline { pc_id: peer });
    }
    assert!(flooder.lanes.meter.control.load(Ordering::Acquire) <= CONTROL_ALLOWANCE);
    honest.about(peer, &ServerMsg::PcOnline { pc_id: peer });
    assert_eq!(
        honest.lanes.streams().queues[&peer].items.len(),
        1,
        "a flooder can't crowd out another socket's relay messages"
    );
}

#[test]
fn address_groups_nest_from_fine_to_coarse() {
    let state = RelayState::new();
    let keys: Vec<AddressKey> =
        state.address_levels("2001:db8:1:2:3:4:5:6".parse().unwrap()).into_iter().map(|l| l.key).collect();
    let expected: Vec<AddressKey> = vec![
        ("2001:db8:1:2::".parse().unwrap(), 64),
        ("2001:db8:1::".parse().unwrap(), 56),
        ("2001:db8:1::".parse().unwrap(), 48),
        ("2001:db8::".parse().unwrap(), 32),
    ];
    assert_eq!(keys, expected);
    let mapped: Vec<AddressKey> =
        state.address_levels("::ffff:203.0.113.7".parse().unwrap()).into_iter().map(|l| l.key).collect();
    assert_eq!(mapped, vec![("203.0.113.7".parse().unwrap(), 32), ("203.0.113.0".parse().unwrap(), 24)]);
}

#[test]
fn a_carrier_prefix_admits_hundreds_of_subscribers() {
    let state = RelayState::new();
    let guards: Vec<_> =
        (0..300).map(|i| state.admit(format!("2001:db8:{i:x}:1::1").parse().unwrap()).expect("admitted")).collect();
    assert_eq!(state.connections(), guards.len());
}

fn unlimited() -> RateLimit {
    RateLimit { bytes_per_sec: f64::MAX, burst_bytes: f64::MAX, msgs_per_sec: 1e9, burst_msgs: 1e9 }
}

#[test]
fn one_tenant_with_several_64s_does_not_lock_out_its_48_neighbour() {
    let state = RelayState::with_config(RelayConfig { max_connections_per_ip: 16, ..RelayConfig::default() });
    let mut held = Vec::new();
    for net in 0..4 {
        let ip: IpAddr = format!("2001:db8:1:{net:x}::1").parse().unwrap();
        for _ in 0..16 {
            held.push(state.admit(ip).expect("within the /64 cap"));
        }
        for _ in 0..25 {
            assert_eq!(state.admit(ip).err(), Some(StatusCode::TOO_MANY_REQUESTS));
        }
    }
    assert_eq!(
        state.admit("2001:db8:1:7::1".parse().unwrap()).err(),
        Some(StatusCode::TOO_MANY_REQUESTS),
        "the /56 is full"
    );
    for _ in 0..4 {
        held.push(state.admit("2001:db8:1:100::1".parse().unwrap()).expect("a neighbour /56 still connects"));
    }
}

#[test]
fn fresh_64s_spend_their_prefixes_connect_budget() {
    let state = RelayState::new();
    let admitted = (0..200).filter(|i| state.admit(format!("2001:db8:1:{i:x}::1").parse().unwrap()).is_ok()).count();
    let burst = state.config.connect_rate.burst_msgs as usize * state.config.max_connections_per_v6_56
        / state.config.max_connections_per_ip;
    assert!((burst..=burst + 2).contains(&admitted), "{admitted} fresh /64s got in, the /56 allows {burst}");
    assert!(state.admit("2001:db8:1:100::1".parse().unwrap()).is_ok(), "another /56 of the /48 is not held up");
    assert!(state.admit("2001:db8:1:0::1".parse().unwrap()).is_ok(), "nor a /64 the relay already knows");
}

#[test]
fn fresh_64s_in_known_56s_still_spend_the_48s_connect_budget() {
    let state = RelayState::new();
    let seeds: Vec<ConnGuard> = (0..100u32)
        .filter_map(|s56| state.admit(format!("2001:db8:1:{:x}::1", s56 << 8).parse().unwrap()).ok())
        .collect();
    let mut admitted = 0;
    for s56 in 0..100u32 {
        for s64 in 1..60u32 {
            admitted +=
                usize::from(state.admit(format!("2001:db8:1:{:x}::1", (s56 << 8) | s64).parse().unwrap()).is_ok());
        }
    }
    let burst = state.config.connect_rate.burst_msgs as usize * state.config.max_connections_per_site
        / state.config.max_connections_per_ip;
    assert!(
        seeds.len() + admitted <= burst + 10,
        "{} seeds and {admitted} fresh /64s got in, the /48 allows {burst}",
        seeds.len()
    );
}

#[test]
fn neighbours_spending_a_24s_connect_budget_do_not_lock_out_its_other_addresses() {
    let state = RelayState::new();
    let mut held: Vec<ConnGuard> = (0..4).map(|_| state.admit("198.51.100.200".parse().unwrap()).unwrap()).collect();
    for host in 1..=8 {
        held.extend((0..4).map(|_| state.admit(format!("198.51.100.{host}").parse().unwrap()).unwrap()));
    }
    std::thread::sleep(Duration::from_millis(1500));
    for host in 1..=8 {
        for _ in 0..40 {
            held.extend(state.admit(format!("198.51.100.{host}").parse().unwrap()));
        }
    }
    assert_eq!(state.admit("198.51.100.1".parse().unwrap()).err(), Some(StatusCode::TOO_MANY_REQUESTS));
    held.push(state.admit("198.51.100.77".parse().unwrap()).expect("an address the relay has not seen yet"));
    held.push(state.admit("198.51.100.200".parse().unwrap()).expect("a neighbour the relay knows"));
}

#[test]
fn rotating_through_fresh_prefixes_keeps_the_address_table_bounded() {
    let state = RelayState::with_config(RelayConfig {
        max_connections: 4,
        connect_rate: unlimited(),
        ..RelayConfig::default()
    });
    let cap = 4 * SLOTS_PER_CONNECTION;
    for i in 0..1000u32 {
        drop(state.admit(format!("2001:db8:{:x}:{:x}::1", i >> 8, i & 0xff).parse().unwrap()));
        assert!(
            state.address_slots.len() <= cap + 4,
            "{} address groups after {i} rotations",
            state.address_slots.len()
        );
    }
}

#[test]
fn concurrent_upgrades_never_overshoot_an_address_cap() {
    let state = RelayState::with_config(RelayConfig {
        max_connections_per_ip: 4,
        connect_rate: unlimited(),
        ..RelayConfig::default()
    });
    let barrier = std::sync::Barrier::new(32);
    let admitted = std::thread::scope(|scope| {
        let tries: Vec<_> = (0..32)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    state.admit("203.0.113.77".parse().unwrap()).ok()
                })
            })
            .collect();
        tries.into_iter().filter_map(|t| t.join().unwrap()).collect::<Vec<_>>()
    });
    assert_eq!(admitted.len(), 4);
}

fn killed(sockets: &[Socket]) -> usize {
    sockets.iter().filter(|s| s.1.lanes.killed.load(Ordering::Acquire)).count()
}

#[tokio::test]
async fn a_full_address_replaces_its_longest_silent_socket() {
    let ping = Duration::from_millis(100);
    let state = RelayState::with_config(RelayConfig {
        max_connections_per_ip: 2,
        ping_interval: ping,
        ..RelayConfig::default()
    });
    let held: Vec<Socket> = (0..2).map(|_| socket_from(&state, "192.0.2.7")).collect();
    assert_eq!(state.admit("192.0.2.7".parse().unwrap()).err(), Some(StatusCode::TOO_MANY_REQUESTS), "both are live");
    tokio::time::sleep(ping * 2).await;
    held[0].1.lanes.hear();
    let newcomer = state.admit("192.0.2.7".parse().unwrap()).expect("a dead socket of the address makes room");
    assert!(!held[0].1.lanes.killed.load(Ordering::Acquire) && held[1].1.lanes.killed.load(Ordering::Acquire));
    assert_eq!(state.connections(), 2);
    drop(newcomer);
}

#[tokio::test]
async fn a_full_relay_makes_room_for_a_smaller_group_once_per_interval() {
    let state = RelayState::with_config(RelayConfig { max_connections: 4, ..RelayConfig::default() });
    let held: Vec<Socket> = (0..4).map(|_| socket_from(&state, "192.0.2.1")).collect();
    assert_eq!(state.admit("192.0.2.1".parse().unwrap()).err(), Some(StatusCode::SERVICE_UNAVAILABLE));
    let newcomer = state.admit("198.51.100.1".parse().unwrap()).expect("a smaller group takes the newest seat");
    assert!(held[3].1.lanes.killed.load(Ordering::Acquire));
    assert_eq!(state.connections(), 4, "the closed socket gives its seat up at once");
    for host in 2..22 {
        assert_eq!(
            state.admit(format!("198.51.100.{host}").parse().unwrap()).err(),
            Some(StatusCode::SERVICE_UNAVAILABLE)
        );
    }
    assert_eq!(killed(&held), 1, "open-and-close churn from one network evicts once per interval");
    drop(newcomer);
}

fn fill_48(state: &RelayState) -> Vec<Socket> {
    let mut held = Vec::new();
    for i in 0..4u32 {
        for j in 0..4u32 {
            for _ in 0..16 {
                held.push(socket_from(state, &format!("2001:db8:1:{:x}::1", (i << 8) | j)));
            }
        }
    }
    held
}

#[tokio::test]
async fn a_tenant_keeping_its_sockets_young_cannot_hold_a_full_48() {
    let state = RelayState::with_config(RelayConfig { connect_rate: unlimited(), ..RelayConfig::default() });
    let held = fill_48(&state);
    assert_eq!(held.len(), 256);
    let neighbour =
        state.admit("2001:db8:1:ff00::1".parse().unwrap()).expect("a neighbour /56 trims the largest, young or not");
    assert_eq!(killed(&held), 1);
    assert_eq!(
        state.admit("2001:db8:1:ff02::1".parse().unwrap()).err(),
        Some(StatusCode::TOO_MANY_REQUESTS),
        "once per interval"
    );
    drop(neighbour);
}

#[tokio::test]
async fn trimming_its_own_64s_does_not_shut_a_48_for_its_neighbours() {
    let state = RelayState::with_config(RelayConfig { connect_rate: unlimited(), ..RelayConfig::default() });
    let held = fill_48(&state);
    let own = state.admit("2001:db8:1:5::1".parse().unwrap()).expect("a fresh /64 in a full /56 trims a sibling");
    assert_eq!(killed(&held), 1);
    let neighbour = state.admit("2001:db8:1:ff00::1".parse().unwrap()).expect("the /48 neighbour still gets in");
    assert_eq!(killed(&held), 2);
    drop((own, neighbour));
}

#[tokio::test]
async fn the_largest_tenant_trimming_itself_every_interval_does_not_shut_its_48() {
    let state = RelayState::with_config(RelayConfig { connect_rate: unlimited(), ..RelayConfig::default() });
    let mut held = Vec::new();
    for s56 in 0..4u32 {
        for s64 in 0..2u32 {
            held.extend((0..32).map(|_| socket_from(&state, &format!("2001:db8:1:{:x}::1", (s56 << 8) | s64))));
        }
    }
    held.extend((4..8u32).map(|s56| socket_from(&state, &format!("2001:db8:1:{:x}::1", s56 << 8))));
    assert_eq!(killed(&held), 4, "each small /56 of the tenant trimmed one of its big ones");
    let neighbour = state.admit("2001:db8:1:ff00::1".parse().unwrap()).expect("a neighbour /56 still gets a seat");
    assert_eq!(killed(&held), 5);
    drop(neighbour);
}

#[tokio::test]
async fn the_largest_tenants_trimming_themselves_do_not_shut_a_full_relay() {
    let state = RelayState::with_config(RelayConfig {
        max_connections: 64,
        max_connections_per_ip: 16,
        max_connections_per_site: 16,
        connect_rate: unlimited(),
        ..RelayConfig::default()
    });
    let mut held = Vec::new();
    for net in 0..4 {
        held.extend((0..16).map(|_| socket_from(&state, &format!("198.51.{net}.1"))));
    }
    held.extend((10..14).map(|net| socket_from(&state, &format!("198.51.{net}.1"))));
    assert_eq!(killed(&held), 4);
    let newcomer = state.admit("192.0.2.1".parse().unwrap()).expect("a newcomer from another /24 still gets a seat");
    assert_eq!(killed(&held), 5);
    drop(newcomer);
}

#[tokio::test]
async fn a_full_prefix_trims_its_largest_customer_for_a_new_one() {
    let state = RelayState::with_config(RelayConfig {
        max_connections_per_v6_56: 192,
        max_connections_per_site: 192,
        max_connections_per_v6_32: 4 * 192,
        connect_rate: unlimited(),
        ..RelayConfig::default()
    });
    let mut held = Vec::new();
    for site in 0..4 {
        for n in 0..192 {
            held.push(socket_from(&state, &format!("2001:db8:{site:x}:{:x}::1", n / 16)));
        }
    }
    let fresh = state.admit("2001:db8:9::1".parse().unwrap()).expect("a new customer in the full /32 gets in");
    assert_eq!(killed(&held), 1);
    assert_eq!(
        state.admit("2001:db8:9:1::1".parse().unwrap()).err(),
        Some(StatusCode::TOO_MANY_REQUESTS),
        "that customer waits"
    );
    let other = state.admit("2001:db8:a::1".parse().unwrap()).expect("another new customer trims another site");
    assert_eq!(killed(&held), 2);
    let sites: HashSet<IpAddr> =
        held.iter().filter(|s| s.1.lanes.killed.load(Ordering::Acquire)).map(|s| s.0.prefix.unwrap()).collect();
    assert_eq!(sites.len(), 2, "a site loses one socket per interval");
    drop((fresh, other));
}

#[test]
fn one_network_spends_only_its_share_of_the_manual_code_budget() {
    let state = RelayState::new();
    let (a, b) = (network_of("203.0.113.5".parse().unwrap()), network_of("198.51.100.5".parse().unwrap()));
    assert_eq!(a, network_of("203.0.113.200".parse().unwrap()));
    for _ in 0..MANUAL_MISS_MAX / MANUAL_MISS_SHARE {
        assert!(state.manual_guesses_left(a));
        state.note_manual_miss(a);
    }
    assert!(!state.manual_guesses_left(a));
    assert!(state.manual_guesses_left(b));
}

#[test]
fn many_guessing_networks_cannot_switch_manual_pairing_off_for_a_new_one() {
    let state = RelayState::new();
    let share = MANUAL_MISS_MAX / MANUAL_MISS_SHARE;
    for g in 0..20 {
        let net = network_of(format!("203.0.{g}.1").parse().unwrap());
        for _ in 0..share {
            state.note_manual_miss(net);
        }
    }
    assert!(!state.manual_guesses_left(network_of("203.0.5.1".parse().unwrap())));
    let guesser = network_of("203.0.200.1".parse().unwrap());
    state.note_manual_miss(guesser);
    assert!(!state.manual_guesses_left(guesser), "a network that guessed wrong waits once the budget is spent");
    assert!(
        state.manual_guesses_left(network_of("198.51.100.5".parse().unwrap())),
        "a network with no miss still pairs"
    );
}

#[test]
fn an_approved_pairing_gets_time_to_confirm_but_an_open_one_does_not() {
    let state = RelayState::new();
    let (pc_id, pc_conn, pair_id) = (Uuid::new_v4(), Uuid::new_v4(), "00000000000000e1");
    assert!(open_pair_room(&state, pc_id, pc_conn, pair_id, None));
    assert!(!extend_pair_room(&state, pair_id, pc_conn), "nobody joined yet");
    let opened = state.pair_rooms.get(pair_id).unwrap().opened;
    if let Some(mut room) = state.pair_rooms.get_mut(pair_id) {
        room.viewer_id = Some(Uuid::new_v4());
        room.expires_at = Instant::now() + Duration::from_secs(5);
    }
    assert!(!extend_pair_room(&state, pair_id, Uuid::new_v4()), "only the PC's own connection");
    assert!(extend_pair_room(&state, pair_id, pc_conn));
    let expires = state.pair_rooms.get(pair_id).unwrap().expires_at;
    assert!(expires >= Instant::now() + PAIR_CONFIRM - Duration::from_secs(1));
    assert!(expires <= opened + PAIR_TTL + PAIR_CONFIRM);
}
