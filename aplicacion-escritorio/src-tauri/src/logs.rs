use crate::config::{Level, now};
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

#[derive(Clone, Serialize)]
pub struct Event {
    time: u64,
    level: Level,
    message: &'static str,
}

#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Buffer>>);

#[derive(Default)]
struct Buffer {
    level: Level,
    events: VecDeque<Event>,
}

impl Log {
    pub fn set_level(&self, level: Level) {
        self.0.lock().unwrap().level = level;
    }

    pub fn push(&self, level: Level, message: &'static str) {
        let mut buffer = self.0.lock().unwrap();
        if level < buffer.level {
            return;
        }
        buffer.events.push_front(Event {
            time: now(),
            level,
            message,
        });
        buffer.events.truncate(200);
    }

    pub fn snapshot(&self) -> Vec<Event> {
        self.0.lock().unwrap().events.iter().cloned().collect()
    }
}
