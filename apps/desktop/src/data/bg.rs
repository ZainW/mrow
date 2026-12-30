use std::sync::mpsc::{Receiver, Sender, channel};

use rune::Waker;

pub struct Bg<M> {
    tx: Sender<M>,
    rx: Receiver<M>,
    waker: Option<Waker>,
    #[cfg(test)]
    pub inert: bool,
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
        }
    }
}

impl<M: Send + 'static> Bg<M> {
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    pub fn spawn(&self, job: impl FnOnce() -> M + Send + 'static) {
        #[cfg(test)]
        if self.inert {
            return;
        }
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            if let Some(w) = waker {
                w();
            }
        });
    }

    /// A job with more than one thing to tell; each is taken in as it's told.
    pub fn stream(&self, job: impl FnOnce(&(dyn Fn(M) + Sync)) + Send + 'static) {
        #[cfg(test)]
        if self.inert {
            return;
        }
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let tell = |msg: M| {
                let _ = tx.send(msg);
                if let Some(w) = &waker {
                    w();
                }
            };
            job(&tell);
        });
    }

    #[cfg(test)]
    pub fn send(&self, msg: M) {
        let _ = self.tx.send(msg);
    }

    pub fn drain(&self) -> Vec<M> {
        self.rx.try_iter().collect()
    }
}
