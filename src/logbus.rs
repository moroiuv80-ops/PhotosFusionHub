//! Jurnal în memorie (ultimele 500 de mesaje), afișat în panoul AI din interfață.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub seq: u64,
    pub t: String,
    pub msg: String,
}

struct Bus {
    seq: u64,
    buf: VecDeque<Entry>,
}

static BUS: Mutex<Bus> = Mutex::new(Bus { seq: 0, buf: VecDeque::new() });
const CAP: usize = 500;

pub fn log(msg: impl Into<String>) {
    let msg = msg.into();
    let t = chrono::Local::now().format("%H:%M:%S").to_string();
    println!("[{t}] {msg}");
    if let Ok(mut b) = BUS.lock() {
        b.seq += 1;
        let seq = b.seq;
        if b.buf.len() == CAP {
            b.buf.pop_front();
        }
        b.buf.push_back(Entry { seq, t, msg });
    }
}

/// Mesajele cu `seq > after`.
pub fn since(after: u64) -> Vec<Entry> {
    BUS.lock().map(|b| b.buf.iter().filter(|e| e.seq > after).cloned().collect()).unwrap_or_default()
}
