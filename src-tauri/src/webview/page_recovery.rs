use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::ObjectExt};
use webkit2gtk::{WebProcessTerminationReason, WebView, WebViewExt};

const ASK_EVERY: Duration = Duration::from_secs(5);
const STUCK_AFTER_MISSES: u32 = 2;
const MAX_RELOADS: usize = 3;
const RELOAD_WINDOW: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
struct Reloads(Vec<Instant>);

impl Reloads {
    fn allow(&mut self, now: Instant) -> bool {
        self.0.retain(|&at| now.duration_since(at) < RELOAD_WINDOW);
        let allowed = self.0.len() < MAX_RELOADS;
        if allowed {
            self.0.push(now);
        }
        allowed
    }
}

#[derive(Default)]
struct Question {
    open: bool,
    misses: u32,
}

#[derive(Debug, PartialEq)]
enum Next {
    Ask,
    Wait,
    Stuck,
}

impl Question {
    fn next(&mut self) -> Next {
        if !self.open {
            self.open = true;
            return Next::Ask;
        }
        self.misses += 1;
        if self.misses == STUCK_AFTER_MISSES { Next::Stuck } else { Next::Wait }
    }

    fn answered(&mut self) -> bool {
        std::mem::take(self).misses >= STUCK_AFTER_MISSES
    }
}

pub fn watch(label: String, page: &WebView) {
    let reloads = Rc::new(RefCell::new(Reloads::default()));
    let question = Rc::new(RefCell::new(Question::default()));

    let (window, allowed, asked, weak) = (label.clone(), reloads.clone(), question.clone(), page.downgrade());
    glib::timeout_add_local(ASK_EVERY, move || {
        let Some(page) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let next = asked.borrow_mut().next();
        match next {
            Next::Ask => {
                let (window, asked) = (window.clone(), asked.clone());
                page.evaluate_javascript("0", None, None, None::<&gio::Cancellable>, move |_| {
                    if asked.borrow_mut().answered() {
                        log::info!("the page in window \"{window}\" answers again");
                    }
                });
            }
            Next::Wait => {}
            Next::Stuck => {
                let seconds = (ASK_EVERY * STUCK_AFTER_MISSES).as_secs();
                if allowed.borrow_mut().allow(Instant::now()) {
                    log::error!("the page in window \"{window}\" hasn't answered for {seconds} s; reloading it");
                    page.terminate_web_process();
                } else {
                    log::error!(
                        "the page in window \"{window}\" is stuck again after {MAX_RELOADS} reloads; leaving it"
                    );
                }
            }
        }
        glib::ControlFlow::Continue
    });

    page.connect_web_process_terminated(move |page, reason| {
        *question.borrow_mut() = Question::default();
        if reason != WebProcessTerminationReason::TerminatedByApi {
            log::error!("the page's process in window \"{label}\" ended ({reason:?})");
            if !reloads.borrow_mut().allow(Instant::now()) {
                return;
            }
        }
        let page = page.clone();
        glib::idle_add_local_once(move || page.reload());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloads_three_times_in_ten_minutes_at_most() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut reloads = Reloads::default();
        assert!([0, 60, 120].into_iter().all(|s| reloads.allow(at(s))));
        assert!(!reloads.allow(at(599)));
        assert!(reloads.allow(at(600)), "the first one is ten minutes old");
        assert!(!reloads.allow(at(601)));
    }

    #[test]
    fn a_page_is_stuck_after_two_missed_turns_and_is_reported_once() {
        let mut question = Question::default();
        assert_eq!([(); 5].map(|()| question.next()), [Next::Ask, Next::Wait, Next::Stuck, Next::Wait, Next::Wait]);
        assert!(question.answered(), "a late answer is worth a line in the log");
        assert_eq!(question.next(), Next::Ask);
        assert!(!question.answered());
        assert_eq!(question.next(), Next::Ask);
    }
}
