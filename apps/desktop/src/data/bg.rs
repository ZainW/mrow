use std::sync::mpsc::{Receiver, Sender, channel};

use rune::Waker;

pub struct Bg<M> {
    tx: Sender<M>,
    rx: Receiver<M>,
    waker: Option<Waker>,
    #[cfg(test)]
    pub inert: bool,
    #[cfg(test)]
    running: std::sync::Arc<()>,
}

impl<M: Send + 'static> Default for Bg<M> {
    fn default() -> Self {
        let (tx, rx) = channel();
        Bg {
            tx,
            rx,
            waker: None,
            #[cfg(test)]
            inert: false,
            #[cfg(test)]
            running: Default::default(),
        }
    }
}

impl<M: Send + 'static> Bg<M> {
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    /// A job with more than one thing to tell; each is taken in as it's told.
    pub fn stream(&self, job: impl FnOnce(&(dyn Fn(M) + Sync)) + Send + 'static) {
        #[cfg(test)]
        if self.inert {
            return;
        }
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        #[cfg(test)]
        let running = self.running.clone();
        std::thread::spawn(move || {
            #[cfg(test)]
            let _running = running;
            let tell = |msg: M| {
                let _ = tx.send(msg);
                if let Some(w) = &waker {
                    w();
                }
            };
            job(&tell);
        });
    }

    pub fn spawn(&self, job: impl FnOnce() -> M + Send + 'static) {
        self.stream(move |tell| tell(job()));
    }

    #[cfg(test)]
    pub fn send(&self, msg: M) {
        let _ = self.tx.send(msg);
    }

    pub fn drain(&self) -> Vec<M> {
        self.rx.try_iter().collect()
    }
}

#[cfg(test)]
impl<M> Bg<M> {
    /// Waits for the jobs that are still running.
    pub fn settle(&self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::sync::Arc::strong_count(&self.running) > 1 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// A job that outlives its test would write its calls on the next one's tape.
#[cfg(test)]
impl<M> Drop for Bg<M> {
    fn drop(&mut self) {
        self.settle();
    }
}
