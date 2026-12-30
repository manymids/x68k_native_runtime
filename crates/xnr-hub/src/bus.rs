//! Bounded in-host topic message bus (`bus.publish` / `bus.receive`, `hp2_multi_vm`).

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_PAYLOAD_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BusMessage {
    pub seq: u64,
    pub topic: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_vm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vm_virtual_cycles: Option<u64>,
    pub payload: Value,
}

pub struct MessageBus {
    max_messages: usize,
    total_queued: usize,
    seq: u64,
    topics: HashMap<String, VecDeque<BusMessage>>,
}

impl MessageBus {
    pub fn new(max_messages: usize) -> Self {
        Self {
            max_messages: max_messages.max(1),
            total_queued: 0,
            seq: 0,
            topics: HashMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.total_queued == 0
    }

    pub fn publish(
        &mut self,
        topic: String,
        from_vm: Option<String>,
        vm_virtual_cycles: Option<u64>,
        payload: Value,
    ) -> Result<BusMessage, String> {
        if topic.is_empty() || topic.len() > 128 {
            return Err("`topic` must be 1..=128 characters".into());
        }
        let encoded_len = payload.to_string().len();
        if encoded_len > MAX_PAYLOAD_BYTES {
            return Err(format!(
                "bus payload ({encoded_len} B) exceeds max {MAX_PAYLOAD_BYTES} B"
            ));
        }
        if self.total_queued >= self.max_messages {
            return Err(format!(
                "message bus queue full (limit: {})",
                self.max_messages
            ));
        }
        self.seq += 1;
        let msg = BusMessage {
            seq: self.seq,
            topic: topic.clone(),
            from_vm,
            vm_virtual_cycles,
            payload,
        };
        self.topics.entry(topic).or_default().push_back(msg.clone());
        self.total_queued += 1;
        Ok(msg)
    }

    pub fn receive(&mut self, topic: &str, max_messages: usize) -> Vec<BusMessage> {
        let count = max_messages.clamp(1, 256);
        let Some(queue) = self.topics.get_mut(topic) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for _ in 0..count {
            let Some(msg) = queue.pop_front() else {
                break;
            };
            self.total_queued = self.total_queued.saturating_sub(1);
            out.push(msg);
        }
        out
    }
}
