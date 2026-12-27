use super::*;

const SEC: Duration = Duration::from_secs(1);

fn pc(n: u8) -> Uuid {
    Uuid::from_bytes([n; 16])
}

fn item(endpoint: &str, body_len: usize) -> ArmItem {
    let body = URL_SAFE_NO_PAD.encode(vec![7u8; body_len]);
    ArmItem {
        endpoint: endpoint.into(),
        vapid: "vapid t=a.b.c, k=d".into(),
        bodies: ArmBodies { lost: body.clone(), restart: body.clone(), sleep: body },
    }
}

fn sealed(body_len: usize) -> Sealed {
    Sealed::of(item("https://fcm.googleapis.com/wp/abc", body_len)).unwrap()
}

fn book_with(per_ip: usize, per_site: usize) -> Book {
    Book::new(AlertTimes::default(), AlertCaps { per_ip, per_site })
}

fn at(site: u8, host: u8) -> Source {
    Source { ip: IpAddr::from([203, 0, site, host]), site: IpAddr::from([203, 0, site, 0]) }
}

fn arm(book: &mut Book, n: u8, first: bool, items: Vec<Sealed>) -> bool {
    book.arm(pc(n), at(0, 1), first, items, Instant::now())
}

fn armed_book(pcs: u8) -> Book {
    let mut book = book_with(100, 100);
    for n in 1..=pcs {
        assert!(arm(&mut book, n, true, vec![sealed(100)]));
    }
    book
}

fn fired_ids(book: &mut Book, now: Instant) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> = book.fire(now, |_| false).into_iter().map(|f| f.pc_id).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn a_reconnect_after_179_s_is_silent_and_after_181_s_was_alerted_once() {
    let t0 = Instant::now();
    let mut book = armed_book(1);
    book.dropped(pc(1), t0);
    assert_eq!(book.next_due(), Some(t0 + 180 * SEC));
    assert!(fired_ids(&mut book, t0 + 179 * SEC).is_empty());
    assert_eq!(book.back(pc(1), t0 + 179 * SEC), None);
    assert_eq!(book.next_due(), None);

    assert!(arm(&mut book, 1, true, vec![sealed(100)]));
    book.dropped(pc(1), t0 + 200 * SEC);
    assert_eq!(fired_ids(&mut book, t0 + 381 * SEC), [pc(1)]);
    assert!(fired_ids(&mut book, t0 + 9000 * SEC).is_empty());
    assert_eq!(book.back(pc(1), t0 + 500 * SEC), Some(300 * SEC));
    assert_eq!(book.back(pc(1), t0 + 501 * SEC), None, "told once");
    assert_eq!(book.bytes, sealed(100).size(), "still being delivered");
    book.delivered(&sealed(100));
    assert_eq!(book.bytes, 0);
}

#[test]
fn a_goodbye_shortens_the_wait_and_picks_the_text_and_off_means_silence() {
    let t0 = Instant::now();
    let mut book = armed_book(3);
    book.bye(pc(1), Goodbye::Sleep, t0);
    book.bye(pc(2), Goodbye::Off, t0);
    book.bye(pc(3), Goodbye::Restart, t0);
    for n in 1..=3 {
        book.dropped(pc(n), t0 + SEC);
    }
    let mut fired = book.fire(t0 + 21 * SEC, |_| false);
    fired.sort_by_key(|f| f.pc_id);
    let words: Vec<_> = fired.iter().map(|f| (f.pc_id, f.last_word)).collect();
    assert_eq!(words, [(pc(1), Some(Goodbye::Sleep)), (pc(3), Some(Goodbye::Restart))]);
    assert_eq!(book.next_due(), None);
}

#[test]
fn an_old_goodbye_no_longer_explains_a_drop() {
    let t0 = Instant::now();
    let mut book = armed_book(1);
    book.bye(pc(1), Goodbye::Sleep, t0);
    book.dropped(pc(1), t0 + 3600 * SEC);
    assert_eq!(book.next_due(), Some(t0 + 3780 * SEC));
    assert_eq!(book.fire(t0 + 3780 * SEC, |_| false)[0].last_word, None);
}

#[test]
fn a_flapping_pc_is_reported_at_most_every_ten_minutes() {
    let t0 = Instant::now();
    let mut book = armed_book(1);
    book.dropped(pc(1), t0);
    assert_eq!(fired_ids(&mut book, t0 + 180 * SEC), [pc(1)]);
    book.back(pc(1), t0 + 190 * SEC);
    assert!(arm(&mut book, 1, true, vec![sealed(100)]));
    book.dropped(pc(1), t0 + 200 * SEC);
    assert!(fired_ids(&mut book, t0 + 779 * SEC).is_empty());
    assert_eq!(fired_ids(&mut book, t0 + 780 * SEC), [pc(1)], "still gone when the ten minutes are over");
}

#[test]
fn many_pcs_dropping_at_once_point_at_the_relays_own_network() {
    let t0 = Instant::now();
    let mut book = armed_book(10);
    for n in 1..=5 {
        book.dropped(pc(n), t0 + u32::from(n) * SEC);
    }
    assert_eq!(book.next_due(), Some(t0 + 181 * SEC), "five are not enough");
    book.dropped(pc(6), t0 + 6 * SEC);
    assert_eq!(book.next_due(), Some(t0 + 601 * SEC));
    for n in 1..=4 {
        book.back(pc(n), t0 + 300 * SEC);
    }
    assert_eq!(fired_ids(&mut book, t0 + 606 * SEC), [pc(5), pc(6)]);

    let mut large = armed_book(40);
    for n in 1..=12 {
        large.dropped(pc(n), t0);
    }
    assert_eq!(large.next_due(), Some(t0 + 180 * SEC), "12 of 40 is not over 30 %");
    large.dropped(pc(13), t0);
    assert_eq!(large.next_due(), Some(t0 + 600 * SEC));

    let mut slow = armed_book(10);
    for n in 1..=10 {
        slow.dropped(pc(n), t0 + u32::from(n) * 20 * SEC);
    }
    assert_eq!(slow.next_due(), Some(t0 + 200 * SEC), "spread over minutes they are separate");
}

#[test]
fn a_pc_that_is_online_is_never_reported() {
    let t0 = Instant::now();
    let mut book = armed_book(1);
    book.dropped(pc(1), t0);
    assert!(book.fire(t0 + 180 * SEC, |_| true).is_empty());
    assert_eq!(book.back(pc(1), t0 + 181 * SEC), None);
}

#[test]
fn a_reconnect_forgets_what_was_armed_before() {
    let t0 = Instant::now();
    let mut book = armed_book(1);
    book.dropped(pc(1), t0);
    book.back(pc(1), t0 + SEC);
    assert_eq!(book.bytes, 0);
    book.dropped(pc(1), t0 + 2 * SEC);
    assert_eq!(book.next_due(), None, "the alert may have been switched off or the device revoked meanwhile");
}

#[test]
fn an_address_holds_only_so_many_pcs_even_after_their_alerts() {
    let t0 = Instant::now();
    let mut book = book_with(2, 3);
    let mut arm = |n: u8, from: Source, now: Instant| {
        let ok = book.arm(pc(n), from, true, vec![sealed(100)], now);
        book.dropped(pc(n), now);
        book.fire(now + 180 * SEC, |_| false);
        ok
    };
    assert!(arm(1, at(0, 1), t0) && arm(2, at(0, 1), t0));
    assert!(!arm(3, at(0, 1), t0 + 200 * SEC), "both alerted within ten minutes");
    assert!(arm(2, at(0, 1), t0 + 200 * SEC), "its own place counts once");
    assert!(arm(3, at(0, 2), t0 + 200 * SEC));
    assert!(!arm(4, at(0, 3), t0 + 200 * SEC), "the whole site is full");
    assert!(arm(4, at(1, 1), t0 + 200 * SEC));
    assert!(arm(5, at(0, 1), t0 + 3600 * SEC), "remembering when a PC left holds no place");
}

#[test]
fn an_alerted_pcs_address_is_forgotten_after_ten_minutes_and_its_time_after_a_day() {
    let t0 = Instant::now();
    let mut book = armed_book(1);
    book.dropped(pc(1), t0);
    assert_eq!(fired_ids(&mut book, t0 + 180 * SEC), [pc(1)]);
    book.sweep(t0 + 779 * SEC);
    assert!(book.pcs[&pc(1)].from.is_some());
    book.sweep(t0 + 780 * SEC);
    assert!(book.pcs[&pc(1)].from.is_none() && book.pcs[&pc(1)].offline_since.is_some());
    book.sweep(t0 + REMEMBERED + SEC);
    assert!(book.pcs.is_empty());
}

#[test]
fn a_full_table_forgets_pcs_that_only_left_a_time() {
    let t0 = Instant::now();
    let mut book = book_with(usize::MAX, usize::MAX);
    for n in 0..MAX_WATCHED_PCS {
        let gone = Watch { last_alert: Some(t0), offline_since: Some(t0), ..Watch::default() };
        book.pcs.insert(Uuid::from_u128(n as u128), gone);
    }
    let new = Uuid::from_u128(u128::MAX);
    assert!(!book.arm(new, at(0, 1), true, vec![sealed(100)], t0 + 599 * SEC));
    assert!(book.arm(new, at(0, 1), true, vec![sealed(100)], t0 + 600 * SEC));
    assert_eq!(book.pcs.len(), 1);
}

#[test]
fn armed_data_is_bounded_per_pc_and_replaced_by_the_first_message() {
    let mut book = book_with(100, 100);
    assert!(arm(&mut book, 1, true, (0..40).map(|_| sealed(100)).collect()));
    assert_eq!(book.pcs[&pc(1)].armed.len(), MAX_ALERT_DEVICES);
    assert!(arm(&mut book, 1, true, vec![sealed(4000); 5]));
    assert!(!arm(&mut book, 1, false, vec![sealed(4000)]), "over 64 KiB");
    assert_eq!(book.pcs[&pc(1)].armed.len(), 5);
    assert_eq!(book.bytes, 5 * sealed(4000).size());
    book.disarm(pc(1));
    assert_eq!(book.bytes, 0);
    book.sweep(Instant::now());
    assert!(book.pcs.is_empty());
}

#[test]
fn only_https_push_services_are_accepted() {
    let ok = |endpoint: &str| Sealed::of(item(endpoint, 10)).is_some();
    assert!(ok("https://fcm.googleapis.com/wp/abc"));
    assert!(ok("https://web.push.apple.com/QH"));
    assert!(ok("https://wns2-par02p.notify.windows.com/w/?token=x"));
    assert!(!ok("http://fcm.googleapis.com/wp/abc"));
    assert!(!ok("https://fcm.googleapis.com:8443/wp/abc"));
    assert!(!ok("https://user@fcm.googleapis.com/wp/abc"));
    assert!(!ok("https://127.0.0.1/x"));
    assert!(!ok("https://evilnotify.windows.com/w"));
    assert!(!ok("https://notify.windows.com.example/w"));
    assert!(
        Sealed::of(ArmItem { vapid: "vapid t=a\r\nHost: x".into(), ..item("https://fcm.googleapis.com/x", 10) })
            .is_none()
    );
    assert!(Sealed::of(item("https://fcm.googleapis.com/x", MAX_BODY + 1)).is_none());
    assert!(Sealed::of(item("https://fcm.googleapis.com/x", 0)).is_none());
}

#[test]
fn the_topic_fits_the_push_standard() {
    let topic = topic_of(pc(1));
    assert_eq!(topic, "6xksxYBXIJ6CJZdVhwJQ4kB6oTAvO-Wl", "the app sends its back-online alert under the same one");
}
