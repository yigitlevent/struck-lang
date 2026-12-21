// The Rust twin of `../src/main.sr`: the same tasks on a pool of four
// threads from the standard library alone, one queue under a lock and a
// channel of one value per task.
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

fn size() -> usize { 64 }

fn work(n: i64) -> i64 {
    (n * 7 + 3) % 1000
}

type Job = Box<dyn FnOnce() + Send>;

fn main() {
    let (sender, receiver) = mpsc::channel::<Job>();
    let receiver = Arc::new(Mutex::new(receiver));
    let mut workers = Vec::new();
    for _ in 0..4 {
        let receiver = Arc::clone(&receiver);
        workers.push(thread::spawn(move || loop {
            let job = receiver.lock().unwrap().recv();
            match job {
                Ok(job) => job(),
                Err(_) => break,
            }
        }));
    }
    let mut tasks = Vec::new();
    for i in 0..size() {
        let n = i as i64;
        let (tx, rx) = mpsc::sync_channel::<i64>(1);
        sender.send(Box::new(move || { let _ = tx.send(work(n)); })).unwrap();
        tasks.push(rx);
    }
    let mut sum: i64 = 0;
    for task in tasks {
        sum += task.recv().unwrap();
    }
    drop(sender);
    for worker in workers {
        worker.join().unwrap();
    }
    println!("{}", sum);
}
