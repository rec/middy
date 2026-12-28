use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[derive(Default)]
pub(super) struct Ingress {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    epoch: u64,
    active: BTreeMap<u64, usize>,
    lost: u64,
    cutoffs: VecDeque<Cutoff>,
}

struct Cutoff {
    epoch: u64,
    lost: u64,
    complete: Option<Box<dyn FnOnce(u64) + Send>>,
}

pub(super) struct Reservation {
    ingress: Arc<Ingress>,
    epoch: u64,
    delivered: bool,
}

impl Ingress {
    pub fn reserve(self: &Arc<Self>) -> Reservation {
        self.reserve_with_loss(0)
    }

    pub fn reserve_with_loss(self: &Arc<Self>, lost: u64) -> Reservation {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.lost = state.lost.saturating_add(lost);
        let epoch = state.epoch;
        *state.active.entry(epoch).or_default() += 1;
        Reservation {
            ingress: Arc::clone(self),
            epoch,
            delivered: false,
        }
    }

    pub fn lose(&self, count: u64) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.lost = state.lost.saturating_add(count);
    }

    pub fn cutoff(&self, complete: impl FnOnce(u64) + Send + 'static) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.epoch += 1;
        let (epoch, lost) = (state.epoch, state.lost);
        state.active.retain(|_, count| *count != 0);
        state.cutoffs.push_back(Cutoff {
            epoch,
            lost,
            complete: Some(Box::new(complete)),
        });
        self.finish_cutoffs(state);
    }

    fn finish_cutoffs<'a>(&'a self, mut state: MutexGuard<'a, State>) {
        while let Some(cutoff) = state.cutoffs.front() {
            if state
                .active
                .first_key_value()
                .is_some_and(|(&epoch, _)| epoch < cutoff.epoch)
            {
                break;
            }
            let cutoff = state.cutoffs.front_mut().expect("pending cutoff");
            let Some(complete) = cutoff.complete.take() else {
                break;
            };
            let lost = cutoff.lost;
            // Keep the cutoff in place until its callback has sealed the prefix.
            drop(state);
            // Reservation teardown can run on a native callback thread.
            if let Err(payload) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| complete(lost)))
            {
                super::native::drop_user_value(payload);
                use std::io::Write;
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "middy: recording cutoff callback panicked"
                );
            }
            state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            state.cutoffs.pop_front();
            self.changed.notify_all();
        }
    }
}

impl Reservation {
    pub fn wait(&self) {
        let mut state = self.ingress.state.lock().unwrap_or_else(|p| p.into_inner());
        while state.cutoffs.front().is_some_and(|c| self.epoch >= c.epoch) {
            state = self
                .ingress
                .changed
                .wait(state)
                .unwrap_or_else(|p| p.into_inner());
        }
    }

    pub fn delivered(&mut self) {
        self.delivered = true;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self.ingress.state.lock().unwrap_or_else(|p| p.into_inner());
        let count = state
            .active
            .get_mut(&self.epoch)
            .expect("active reservation");
        *count -= 1;
        if *count == 0 && self.epoch != state.epoch {
            state.active.remove(&self.epoch);
        }
        if !self.delivered {
            state.lost = state.lost.saturating_add(1);
            for cutoff in &mut state.cutoffs {
                if self.epoch < cutoff.epoch {
                    cutoff.lost = cutoff.lost.saturating_add(1);
                }
            }
        }
        self.ingress.finish_cutoffs(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_panicking_completion_does_not_strand_the_next_cutoff() {
        let ingress = Arc::new(Ingress::default());
        let packet = ingress.reserve();
        let (send, receive) = mpsc::channel();
        ingress.cutoff(|_| panic!("completion failed"));
        ingress.cutoff(move |lost| send.send(lost).unwrap());
        drop(packet);
        assert_eq!(receive.try_recv().unwrap(), 1);
    }
}
