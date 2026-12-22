//! A thread that does one job after another. Windows' sound, screen and shell interfaces must each be
//! used from the thread they were opened on.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;

use tokio::sync::oneshot;
use windows::Win32::System::Com::{COINIT, CoInitializeEx};

use crate::pc::{Done, Fault};

type Job = Box<dyn FnOnce() + Send>;

pub struct Worker(mpsc::Sender<Job>);

impl Worker {
    pub fn start(name: &str, apartment: COINIT) -> Self {
        let (sender, jobs) = mpsc::channel::<Job>();
        let work = move || {
            let _ = unsafe { CoInitializeEx(None, apartment) };
            for job in jobs {
                // A job that crashes has already been logged; the next ones still count.
                let _ = catch_unwind(AssertUnwindSafe(job));
            }
        };
        std::thread::Builder::new().name(name.into()).spawn(work).expect("could not start a thread");
        Self(sender)
    }

    pub async fn run<T: Send + 'static>(&self, job: impl FnOnce() -> Done<T> + Send + 'static) -> Done<T> {
        let (sender, answer) = oneshot::channel();
        let _ = self.0.send(Box::new(move || {
            let _ = sender.send(job());
        }));
        answer.await.unwrap_or_else(|_| Err(Fault::Other("the job crashed".into())))
    }
}
