//! Bounded OSC receive history for the desktop debug console. Never drives hardware.
use std::{collections::VecDeque, net::SocketAddr, sync::Mutex};
use async_osc::{OscMessage, OscType};
use once_cell::sync::Lazy;
use serde::Serialize;

const CAPACITY: usize = 256;

#[derive(Clone, Serialize)]
pub struct Argument {
    kind: &'static str,
    value: String,
}
#[derive(Clone, Serialize)]
pub struct Entry {
    pub sequence: u64,
    time: String,
    pub sender: String,
    pub address: String,
    arguments: Vec<Argument>,
    argument_count: usize,
    pub status: &'static str,
}
#[derive(Default)]
struct History {
    session: u64,
    sequence: u64,
    receiver: String,
    sender_filter: String,
    motors_enabled: bool,
    active: bool,
    enabled: bool,
    received: u64,
    invalid: u64,
    entries: VecDeque<Entry>,
}
#[derive(Serialize)]
pub struct Snapshot {
    session: u64,
    cursor: u64,
    receiver: String,
    sender_filter: String,
    motors_enabled: bool,
    active: bool,
    enabled: bool,
    received: u64,
    invalid: u64,
    pub skipped: u64,
    pub entries: Vec<Entry>,
}
impl History {
    fn push(&mut self, mut entry: Entry) {
        self.sequence += 1;
        entry.sequence = self.sequence;
        if self.entries.len() == CAPACITY { self.entries.pop_front(); }
        self.entries.push_back(entry);
    }
    fn snapshot(&self, after: u64) -> Snapshot {
        Snapshot {
            session: self.session, cursor: self.sequence, receiver: self.receiver.clone(),
            sender_filter: self.sender_filter.clone(), motors_enabled: self.motors_enabled,
            active: self.active, enabled: self.enabled, received: self.received, invalid: self.invalid,
            skipped: if after == 0 { 0 } else { self.entries.front().map(|e| e.sequence.saturating_sub(after.saturating_add(1))).unwrap_or(0) },
            entries: self.entries.iter().filter(|e| e.sequence > after).cloned().collect(),
        }
    }
}
static HISTORY: Lazy<Mutex<History>> = Lazy::new(|| Mutex::new(History::default()));

pub fn start(receiver: SocketAddr, sender_filter: &str, motors_enabled: bool) {
    let mut h = HISTORY.lock().unwrap();
    h.session += 1;
    h.receiver = receiver.to_string();
    h.sender_filter = sender_filter.to_owned();
    h.motors_enabled = motors_enabled;
    h.active = true;
    h.received = 0;
    h.invalid = 0;
    h.entries.clear();
}
pub fn stop() { HISTORY.lock().unwrap().active = false; }
pub fn set_enabled(enabled: bool) {
    let mut h = HISTORY.lock().unwrap();
    h.enabled = enabled;
    if !enabled { h.entries.clear(); }
}
pub fn snapshot(after: u64) -> Snapshot { HISTORY.lock().unwrap().snapshot(after) }

pub fn record(message: &OscMessage, sender: SocketAddr, accepted: bool) {
    {
        let mut h = HISTORY.lock().unwrap();
        h.received += 1;
        if !h.enabled { return; }
    }
    let entry = Entry {
        sequence: 0, time: chrono::Local::now().format("%H:%M:%S%.3f").to_string(),
        sender: sender.to_string(), address: clipped(&message.addr, 256),
        arguments: message.args.iter().take(8).map(|v| describe(v, 0)).collect(),
        argument_count: message.args.len(),
        status: if accepted { "Received" } else { "Sender blocked" },
    };
    let mut h = HISTORY.lock().unwrap();
    if h.enabled { h.push(entry); }
}
pub fn invalid_packet() {
    let mut h = HISTORY.lock().unwrap();
    h.invalid += 1;
    if !h.enabled { return; }
    h.push(Entry {
        sequence: 0, time: chrono::Local::now().format("%H:%M:%S%.3f").to_string(),
        sender: String::new(), address: "Malformed or oversized OSC packet".into(),
        arguments: vec![], argument_count: 0, status: "Decode error",
    });
}
fn clipped(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut text: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() { text.push_str("..."); }
    text
}
fn describe(value: &OscType, depth: usize) -> Argument {
    let (kind, value) = match value {
        OscType::Float(v) => ("float", v.to_string()),
        OscType::Int(v) => ("int", v.to_string()),
        OscType::Double(v) => ("double", v.to_string()),
        OscType::Long(v) => ("int64", v.to_string()),
        OscType::Bool(v) => ("bool", v.to_string()),
        OscType::String(v) => ("string", clipped(v, 160)),
        OscType::Blob(v) => ("blob", format!("{} bytes", v.len())),
        OscType::Char(v) => ("char", v.to_string()),
        OscType::Time(v) => ("time", format!("{}:{}", v.0, v.1)),
        OscType::Color(v) => ("color", format!("{:?}", v)),
        OscType::Midi(v) => ("midi", format!("{:?}", v)),
        OscType::Nil => ("nil", "nil".into()),
        OscType::Inf => ("inf", "inf".into()),
        OscType::Array(v) => ("array", if depth >= 2 { format!("[{} items]", v.content.len()) } else {
            let values = v.content.iter().take(4).map(|v| describe(v, depth + 1).value).collect::<Vec<_>>().join(", ");
            format!("[{}{}]", values, if v.content.len() > 4 { ", ..." } else { "" })
        }),
    };
    Argument { kind, value: clipped(&value, 160) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_history_reports_gaps_and_keeps_typed_values() {
        let mut h = History::default();
        for n in 0..300 {
            h.push(Entry { sequence: 0, time: "now".into(), sender: "192.168.1.20:1234".into(),
                address: format!("/unconfigured/{}", n), arguments: vec![describe(&OscType::Float(0.5), 0)],
                argument_count: 1, status: "Sender blocked" });
        }
        let snapshot = h.snapshot(1);
        assert_eq!(snapshot.entries.len(), CAPACITY);
        assert_eq!(snapshot.skipped, 43);
        assert_eq!(snapshot.entries.last().unwrap().address, "/unconfigured/299");
        assert_eq!(snapshot.entries[0].arguments[0].kind, "float");
        assert!(h.snapshot(300).entries.is_empty());
        assert_eq!(describe(&OscType::Blob(vec![0; 1000]), 0).value, "1000 bytes");
        assert!(describe(&OscType::String("a".repeat(10000)), 0).value.len() <= 163);
        assert_eq!(describe(&OscType::Float(f32::NAN), 0).value, "NaN");
    }
}
