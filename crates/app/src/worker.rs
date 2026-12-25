//! Runs till calls off the UI thread and hands the result back to it.
//!
//! Six lanes: `Lane::Order` runs one job at a time in order (creating,
//! editing and paying an order must never overtake each other); `Lane::Side`
//! is for independent reads (member lookups, lists) so they never wait
//! behind a slow order call; `Lane::Print` talks to printers, which can take
//! seconds to answer or time out; `Lane::Slow` is for work that may take
//! minutes (downloading an update, searching the network for printers), so
//! it never holds up a member scan or a receipt. The till server's control
//! API has two of its own: `Lane::Engine` for its quick answers (status,
//! the start-up watch) and `Lane::EngineLong` for what may take an hour (a
//! backup, a restore, an install code). `done` always runs on the UI thread.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;

type Job = Box<dyn FnOnce() + Send>;
type Done = Box<dyn FnOnce(Box<dyn Any + Send>)>;

#[derive(Clone, Copy)]
pub enum Lane {
    Order,
    Side,
    Print,
    Slow,
    Engine,
    EngineLong,
}

thread_local! {
    static PENDING: RefCell<HashMap<u64, Done>> = RefCell::new(HashMap::new());
    /// Told when a job crashed instead of answering, so nothing waits on it.
    static CRASHED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// What to do (on the UI thread) when a job crashes and its `done` can never
/// run: free whatever was waiting for it (a "Paying…" button, the print
/// queue). The crash itself is in the log.
pub fn on_crash(f: impl Fn() + 'static) {
    CRASHED.with(|c| *c.borrow_mut() = Some(Box::new(f)));
}

static NEXT: AtomicU64 = AtomicU64::new(1);
static ORDER_LANE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static SIDE_LANE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static PRINT_LANE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static SLOW_LANE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static ENGINE_LANE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static ENGINE_LONG_LANE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

fn lane(which: Lane) -> &'static mpsc::Sender<Job> {
    let (cell, name) = match which {
        Lane::Order => (&ORDER_LANE, "till-orders"),
        Lane::Side => (&SIDE_LANE, "till-reads"),
        Lane::Print => (&PRINT_LANE, "printers"),
        Lane::Slow => (&SLOW_LANE, "slow-work"),
        Lane::Engine => (&ENGINE_LANE, "till-server"),
        Lane::EngineLong => (&ENGINE_LONG_LANE, "till-server-long"),
    };
    cell.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                for job in rx {
                    // A panic in one job must not stop the lane.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            })
            .expect("spawn worker");
        tx
    })
}

/// Runs `job` on a worker thread, then `done(result)` on the UI thread.
pub fn spawn<T: Send + 'static>(which: Lane, job: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    PENDING.with(|p| {
        p.borrow_mut().insert(
            id,
            Box::new(move |any: Box<dyn Any + Send>| {
                if let Ok(value) = any.downcast::<T>() {
                    done(*value);
                }
            }),
        )
    });
    let _ = lane(which).send(Box::new(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        let _ = slint::invoke_from_event_loop(move || {
            let cb = PENDING.with(|p| p.borrow_mut().remove(&id));
            match outcome {
                Ok(value) => {
                    if let Some(cb) = cb {
                        cb(Box::new(value));
                    }
                }
                Err(_) => {
                    drop(cb);
                    CRASHED.with(|c| {
                        if let Some(f) = c.borrow().as_ref() {
                            f();
                        }
                    });
                }
            }
        });
    }));
}
