use std::sync::atomic::{AtomicBool, Ordering};

pub struct OneAtATime<'a>(&'a AtomicBool);

impl<'a> OneAtATime<'a> {
    pub fn start(running: &'a AtomicBool) -> Option<Self> {
        (!running.swap(true, Ordering::SeqCst)).then_some(Self(running))
    }
}

impl Drop for OneAtATime<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_run_waits_for_the_first_even_when_that_one_panics() {
        static RUNNING: AtomicBool = AtomicBool::new(false);
        let first = OneAtATime::start(&RUNNING);
        assert!(first.is_some() && OneAtATime::start(&RUNNING).is_none());
        drop(first);
        let panicked = std::thread::spawn(|| {
            let _run = OneAtATime::start(&RUNNING);
            std::panic::resume_unwind(Box::new(()));
        });
        assert!(panicked.join().is_err());
        assert!(OneAtATime::start(&RUNNING).is_some());
    }
}
