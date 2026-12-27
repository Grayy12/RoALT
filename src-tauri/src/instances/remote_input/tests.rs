use super::*;

#[test]
fn only_the_joystick_and_jump_keys_parse() {
    assert_eq!(MoveKey::parse("KeyW").map(MoveKey::scan), Some(0x11));
    assert_eq!(MoveKey::parse("KeyD").map(MoveKey::scan), Some(0x20));
    assert_eq!(MoveKey::parse("Space").map(MoveKey::scan), Some(0x39));
    assert_eq!(MoveKey::parse("KeyQ"), None);
    assert_eq!(MoveKey::parse("Escape"), None);
}

#[cfg(windows)]
#[test]
fn corners_of_the_picture_land_on_the_client_area() {
    let r = RECT { left: 100, top: 50, right: 900, bottom: 650 };
    assert_eq!(scale(r, 0.0, 0.0), POINT { x: 100, y: 50 });
    assert_eq!(scale(r, 1.0, 1.0), POINT { x: 899, y: 649 });
    assert_eq!(scale(r, 0.5, 0.5), POINT { x: 500, y: 350 });
}

#[cfg(windows)]
#[test]
#[ignore]
fn touch_injection_is_available() {
    unsafe { InitializeTouchInjection(MAX_FINGERS as u32, TOUCH_FEEDBACK_NONE) }.expect("touch injection");
}

#[test]
fn only_the_session_that_started_a_drag_moves_or_ends_it_and_a_lift_never_moves() {
    let (mine, theirs) = (Uuid::new_v4(), Uuid::new_v4());
    assert_eq!(drag_step(None, mine, 7, Phase::Down), DragStep::Start);
    assert_eq!(drag_step(Some((mine, 7)), theirs, 7, Phase::Down), DragStep::Ignore);
    assert_eq!(drag_step(Some((mine, 7)), mine, 7, Phase::Move), DragStep::Turn);
    assert_eq!(drag_step(Some((mine, 7)), theirs, 7, Phase::Move), DragStep::Ignore);
    assert_eq!(drag_step(Some((mine, 7)), mine, 8, Phase::Move), DragStep::Ignore);
    assert_eq!(drag_step(Some((mine, 7)), theirs, 7, Phase::Up), DragStep::Ignore);
    assert_eq!(drag_step(Some((mine, 7)), mine, 7, Phase::Up), DragStep::LetGo);
    assert_eq!(drag_step(None, mine, 7, Phase::Up), DragStep::Ignore);
    assert_eq!(drag_step(None, mine, 7, Phase::Move), DragStep::Ignore);
}

#[cfg(windows)]
#[test]
fn a_refreshed_key_that_was_let_go_is_not_pressed_again() {
    let mut keys = Vec::new();
    hold(&mut keys, Uuid::new_v4(), Client::NONE, MoveKey::W, true, true);
    assert!(keys.is_empty(), "a refresh must not bring a client forward or press");
}

#[test]
fn a_press_for_a_pid_that_now_belongs_to_another_process_goes_nowhere() {
    let me = Client { pid: std::process::id(), started: process::start_time(std::process::id()) };
    assert!(same_client(me));
    assert!(!same_client(Client { started: me.started.map(|t| t + 1), ..me }));
    #[cfg(windows)]
    {
        let mut keys = Vec::new();
        hold(&mut keys, Uuid::new_v4(), Client { started: me.started.map(|t| t + 1), ..me }, MoveKey::W, true, false);
        assert!(keys.is_empty());
    }
}

#[test]
fn one_device_cannot_fill_the_queue_for_another_with_several_sessions_or_lifts() {
    let (flooder, other) = (Uuid::new_v4(), Uuid::new_v4());
    let mut queued = Vec::new();
    let presses = (0..3 * QUEUE).filter(|_| take_slot(&mut queued, flooder, false)).count();
    assert_eq!(presses, DEVICE_QUEUE, "its sessions share one share");
    let lifts = (0..3 * QUEUE).filter(|_| take_slot(&mut queued, flooder, true)).count();
    assert_eq!(lifts, DEVICE_QUEUE);
    assert!(presses + lifts < QUEUE);
    assert!(take_slot(&mut queued, other, false));
    for _ in 0..presses {
        free_slot(&mut queued, flooder, false);
    }
    for _ in 0..lifts {
        free_slot(&mut queued, flooder, true);
    }
    assert_eq!(queued, vec![(other, 1, 0)]);
}

#[cfg(windows)]
#[test]
fn one_device_holds_at_most_half_the_fingers() {
    let (greedy, other) = (Uuid::new_v4(), Uuid::new_v4());
    let finger = |device, contact| Finger {
        owner: Uuid::new_v4(),
        device,
        phone: contact,
        contact,
        hwnd: HWND::default(),
        at: POINT::default(),
        seen: Instant::now(),
    };
    let mut down: Vec<Finger> = (0..DEVICE_FINGERS as u32).map(|c| finger(greedy, c)).collect();
    assert!(!finger_free(&down, greedy));
    assert!(finger_free(&down, other));
    down.extend((0..DEVICE_FINGERS as u32).map(|c| finger(other, c + 10)));
    assert!(!finger_free(&down, Uuid::new_v4()), "nobody gets past the ten Windows takes");
}

#[test]
fn nothing_is_queued_once_roalt_is_exiting() {
    release_now(Duration::ZERO);
    #[cfg(windows)]
    assert!(blocked());
    assert!(!key(Uuid::new_v4(), Uuid::new_v4(), Client::NONE, MoveKey::W, true, false));
    assert!(!touch(Uuid::new_v4(), Uuid::new_v4(), Client::NONE, 0, 0.5, 0.5, Phase::Up));
}

#[test]
fn held_input_goes_stale_after_three_quarters_of_a_second() {
    let t0 = Instant::now();
    assert!(!stale(t0, t0 + Duration::from_millis(749)));
    assert!(stale(t0, t0 + STALE));
    assert!(!stale(t0 + Duration::from_secs(1), t0));
}

#[test]
fn a_release_drops_only_what_the_owner_queued_before_it() {
    let (owner, other) = (Uuid::new_v4(), Uuid::new_v4());
    let released = [(owner, 10)];
    assert!(superseded(&released, owner, 9));
    assert!(!superseded(&released, owner, 10), "input sent after a release (rejoin, role change) must apply");
    assert!(!superseded(&released, other, 3));
}

#[test]
fn a_session_letting_go_over_and_over_keeps_one_entry_and_never_reaches_others() {
    let (flooder, other) = (Uuid::new_v4(), Uuid::new_v4());
    let mut released = vec![(other, 3)];
    for at in 0..10_000 {
        remember(&mut released, flooder, at);
    }
    remember(&mut released, flooder, 5);
    assert_eq!(released, vec![(other, 3), (flooder, 9_999)]);
    assert!(!superseded(&released, other, 3), "another session's later input still applies");
}

#[test]
fn nothing_but_lifts_runs_while_windows_is_locked() {
    let o = Uuid::new_v4();
    let press = Event::Key { owner: o, client: Client::NONE, key: MoveKey::W, down: true, repeat: false };
    let lift = Event::Touch { owner: o, client: Client::NONE, finger: 0, x: 0.0, y: 0.0, phase: Phase::Up };
    assert!(runs(&press, false) && !runs(&press, true));
    assert!(runs(&lift, true));
    assert!(!runs(&Event::Camera { owner: o, client: Client::NONE, x: 0.0, y: 0.0, phase: Phase::Move }, true));
}

#[test]
fn lifts_are_releases_and_presses_are_not() {
    let o = Uuid::new_v4();
    assert!(Event::Key { owner: o, client: Client::NONE, key: MoveKey::W, down: false, repeat: false }.is_release());
    assert!(Event::Camera { owner: o, client: Client::NONE, x: 0.0, y: 0.0, phase: Phase::Up }.is_release());
    assert!(
        !Event::Touch { owner: o, client: Client::NONE, finger: 0, x: 0.0, y: 0.0, phase: Phase::Move }.is_release()
    );
}

#[test]
fn a_stuck_input_thread_is_let_go_of_once_per_stuck_event() {
    let mut fired = 0;
    assert!(!overdue(0, &mut fired, 10_000), "a thread waiting for events is not stuck");
    assert!(!overdue(1_000, &mut fired, 999));
    assert!(overdue(1_000, &mut fired, 1_000));
    assert!(!overdue(1_000, &mut fired, 5_000), "the same stuck event is let go of once");
    assert!(overdue(6_000, &mut fired, 6_100), "a later stuck event is let go of again");
}

#[test]
fn restoring_a_minimized_client_for_as_long_as_it_may_take_is_not_a_stuck_thread() {
    let mut fired = 0;
    let longest = (window::UNHIDE_TIME + RESTORED).as_millis() as u64;
    assert!(!overdue(busy_until(0, restoring()), &mut fired, longest));
    assert!(overdue(busy_until(0, STALE), &mut fired, longest), "an ordinary event that long is");
}

#[test]
fn what_is_pressed_is_tracked_so_exit_can_lift_it() {
    let pressed = AtomicU8::new(0);
    mark(&pressed, MoveKey::W.bit(), true);
    mark(&pressed, MoveKey::Jump.bit(), true);
    mark(&pressed, RIGHT_BUTTON, true);
    mark(&pressed, MoveKey::W.bit(), false);
    mark(&pressed, MoveKey::A.bit(), false);
    let bits = pressed.load(Ordering::SeqCst);
    assert_eq!(held_keys(bits).collect::<Vec<_>>(), [MoveKey::Jump]);
    assert_ne!(bits & RIGHT_BUTTON, 0);
    assert!(MoveKey::ALL.iter().all(|k| k.bit() & RIGHT_BUTTON == 0));
    mark(&pressed, RIGHT_BUTTON, false);
    assert_eq!(pressed.load(Ordering::SeqCst), MoveKey::Jump.bit());
}

#[cfg(windows)]
#[test]
fn a_drag_point_is_on_the_client_area_only_inside_it() {
    let r = RECT { left: 100, top: 50, right: 900, bottom: 650 };
    assert!(inside(r, POINT { x: 100, y: 50 }) && inside(r, POINT { x: 899, y: 649 }));
    assert!(!inside(r, POINT { x: 900, y: 300 }) && !inside(r, POINT { x: 500, y: 49 }));
}

#[cfg(windows)]
#[test]
fn a_camera_turn_stops_at_the_client_edge_and_waits_while_the_cursor_is_off_it() {
    let r = RECT { left: 100, top: 50, right: 900, bottom: 650 };
    let mid = POINT { x: 500, y: 350 };
    assert_eq!(stop_at_edge(r, mid, 40, -30), (40, -30));
    assert_eq!(stop_at_edge(r, mid, 1_000, -1_000), (399, -300));
    assert_eq!(stop_at_edge(r, POINT { x: 899, y: 50 }, 25, -25), (0, 0));
    assert_eq!(stop_at_edge(r, POINT { x: 899, y: 50 }, -25, 25), (-25, 25));
    assert_eq!(stop_at_edge(r, POINT { x: 950, y: 350 }, -25, 0), (0, 0));
}

#[cfg(windows)]
#[test]
fn a_contact_is_a_small_touch_around_the_point() {
    let c = contact(3, POINT { x: 10, y: 20 }, POINTER_FLAG_DOWN);
    assert_eq!(c.pointerInfo.pointerType, PT_TOUCH);
    assert_eq!(c.pointerInfo.pointerId, 3);
    assert_eq!(c.rcContact, RECT { left: 8, top: 18, right: 12, bottom: 22 });
}
