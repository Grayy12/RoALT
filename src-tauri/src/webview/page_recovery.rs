use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use webkit2gtk::{WebProcessTerminationReason, WebView, WebViewExt};

const STUCK: Duration = Duration::from_secs(10);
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

pub fn watch(label: String, page: &WebView) {
    let reloads = Rc::new(RefCell::new(Reloads::default()));
    let stuck_since = Rc::new(Cell::new(None::<Instant>));

    let (window, allowed) = (label.clone(), reloads.clone());
    page.connect_is_web_process_responsive_notify(move |page| {
        if page.is_web_process_responsive() {
            if stuck_since.take().is_some() {
                log::info!("the page in window \"{window}\" answers again");
            }
            return;
        }
        log::warn!("the page in window \"{window}\" stopped answering");
        stuck_since.set(Some(Instant::now()));
        let (page, window, allowed, stuck_since) = (page.clone(), window.clone(), allowed.clone(), stuck_since.clone());
        glib::timeout_add_local_once(STUCK, move || {
            if stuck_since.get().is_none_or(|since| since.elapsed() < STUCK) {
                return;
            }
            if allowed.borrow_mut().allow(Instant::now()) {
                log::error!("the page in window \"{window}\" hasn't answered for {} s; reloading it", STUCK.as_secs());
                stuck_since.set(None);
                page.terminate_web_process();
            } else {
                log::error!("the page in window \"{window}\" is stuck again after {MAX_RELOADS} reloads; leaving it");
            }
        });
    });

    page.connect_web_process_terminated(move |page, reason| {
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
}
