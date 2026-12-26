//! 有界、可序列化的增量同步日志状态机。
//!
//! 只维护设备身份、显式信任对端、收发序号与待确认批次；加密、网络、持久化、
//! 确认流程和文本隐私由调用方负责。本模块不打印或记录任何条目文本。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const MAX_ITEMS: usize = 8;
pub const MAX_ITEM_BYTES: usize = 512;
pub const MAX_PENDING: usize = 64;
pub const MAX_PEERS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalError {
    InvalidDevice,
    InvalidPeer,
    SelfPeer,
    PeerLimit,
    UnknownPeer,
    UntrustedPeer,
    InvalidDelta,
    QueueFull,
    EmptyQueue,
    AckMismatch,
    UnexpectedSequence,
    SequenceConflict,
    SequenceOverflow,
    InvalidState,
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidDevice => "device id must be a lowercase UUID v4",
            Self::InvalidPeer => "peer id must be a lowercase UUID v4",
            Self::SelfPeer => "peer id must differ from the local device id",
            Self::PeerLimit => "peer limit reached",
            Self::UnknownPeer => "peer is not known",
            Self::UntrustedPeer => "peer is not trusted",
            Self::InvalidDelta => "delta is invalid",
            Self::QueueFull => "pending queue is full",
            Self::EmptyQueue => "pending queue is empty",
            Self::AckMismatch => "delta does not match the pending head",
            Self::UnexpectedSequence => "delta sequence is not the next expected sequence",
            Self::SequenceConflict => "delta sequence conflicts with a different payload",
            Self::SequenceOverflow => "sequence number overflow",
            Self::InvalidState => "journal state is invalid",
        };
        f.write_str(message)
    }
}

impl std::error::Error for JournalError {}

/// 校验固定的小写 UUID v4 标准连字符形式。
fn valid_uuid_v4(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, &byte)| match index {
        8 | 13 | 18 | 23 => byte == b'-',
        14 => byte == b'4',
        19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
        _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
    })
}

/// 1..=8 条普通非空文本，每条 UTF-8 字节数不超过 512。
fn valid_items(items: &[String]) -> bool {
    !items.is_empty()
        && items.len() <= MAX_ITEMS
        && items
            .iter()
            .all(|item| !item.is_empty() && item.len() <= MAX_ITEM_BYTES)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delta {
    pub device: String,
    pub seq: u64,
    pub items: Vec<String>,
}

impl Delta {
    pub fn validate(&self) -> Result<(), JournalError> {
        if !valid_uuid_v4(&self.device) {
            return Err(JournalError::InvalidDevice);
        }
        if self.seq == 0 || !valid_items(&self.items) {
            return Err(JournalError::InvalidDelta);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PeerState {
    trusted: bool,
    cursor: u64,
    last_items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    device: String,
    next_seq: u64,
    pending: Vec<Delta>,
    peers: BTreeMap<String, PeerState>,
}

impl Journal {
    pub fn new(device: &str) -> Result<Self, JournalError> {
        if !valid_uuid_v4(device) {
            return Err(JournalError::InvalidDevice);
        }
        Ok(Self {
            device: device.to_owned(),
            next_seq: 1,
            pending: Vec::new(),
            peers: BTreeMap::new(),
        })
    }

    /// 反序列化后校验全部有界性与序号不变量。
    pub fn validate(&self) -> Result<(), JournalError> {
        if !valid_uuid_v4(&self.device) {
            return Err(JournalError::InvalidDevice);
        }
        if self.next_seq == 0 {
            return Err(JournalError::InvalidState);
        }
        if self.peers.len() > MAX_PEERS {
            return Err(JournalError::PeerLimit);
        }
        for (peer, state) in &self.peers {
            if !valid_uuid_v4(peer) {
                return Err(JournalError::InvalidPeer);
            }
            if peer == &self.device {
                return Err(JournalError::SelfPeer);
            }
            if state.cursor == 0 {
                if !state.last_items.is_empty() {
                    return Err(JournalError::InvalidState);
                }
            } else if !valid_items(&state.last_items) {
                return Err(JournalError::InvalidState);
            }
        }
        if self.pending.len() > MAX_PENDING {
            return Err(JournalError::QueueFull);
        }
        if self.pending.is_empty() {
            return Ok(());
        }
        let mut expected = self
            .next_seq
            .checked_sub(self.pending.len() as u64)
            .filter(|&seq| seq >= 1)
            .ok_or(JournalError::InvalidState)?;
        for delta in &self.pending {
            delta.validate()?;
            if delta.device != self.device || delta.seq != expected {
                return Err(JournalError::InvalidState);
            }
            expected = expected.checked_add(1).ok_or(JournalError::InvalidState)?;
        }
        if expected != self.next_seq {
            return Err(JournalError::InvalidState);
        }
        Ok(())
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    /// 显式信任对端；重新信任已撤销对端时保留旧游标与最近正文。
    pub fn pair(&mut self, peer: &str) -> Result<(), JournalError> {
        if !valid_uuid_v4(peer) {
            return Err(JournalError::InvalidPeer);
        }
        if peer == self.device {
            return Err(JournalError::SelfPeer);
        }
        if let Some(state) = self.peers.get_mut(peer) {
            state.trusted = true;
            return Ok(());
        }
        if self.peers.len() >= MAX_PEERS {
            return Err(JournalError::PeerLimit);
        }
        self.peers.insert(
            peer.to_owned(),
            PeerState {
                trusted: true,
                cursor: 0,
                last_items: Vec::new(),
            },
        );
        Ok(())
    }

    /// 撤销信任但保留游标，禁止接收时自动恢复。
    pub fn revoke(&mut self, peer: &str) -> Result<(), JournalError> {
        if !valid_uuid_v4(peer) {
            return Err(JournalError::InvalidPeer);
        }
        let state = self.peers.get_mut(peer).ok_or(JournalError::UnknownPeer)?;
        state.trusted = false;
        Ok(())
    }

    /// 仅返回当前启用的对端。
    pub fn peers(&self) -> Vec<String> {
        self.peers
            .iter()
            .filter(|(_, state)| state.trusted)
            .map(|(peer, _)| peer.clone())
            .collect()
    }

    /// 返回该已信任对端下一条期望接收的序号。
    pub fn next_for(&self, peer: &str) -> Result<u64, JournalError> {
        let state = self.peers.get(peer).ok_or(JournalError::UnknownPeer)?;
        if !state.trusted {
            return Err(JournalError::UntrustedPeer);
        }
        state
            .cursor
            .checked_add(1)
            .ok_or(JournalError::SequenceOverflow)
    }

    /// 将一批已审核文本排入待确认队列，分配下一个本地单调序号。
    pub fn enqueue(&mut self, items: Vec<String>) -> Result<(), JournalError> {
        if !valid_items(&items) {
            return Err(JournalError::InvalidDelta);
        }
        if self.pending.len() >= MAX_PENDING {
            return Err(JournalError::QueueFull);
        }
        if self.next_seq == 0 {
            return Err(JournalError::InvalidState);
        }
        let next = self
            .next_seq
            .checked_add(1)
            .ok_or(JournalError::SequenceOverflow)?;
        let seq = self.next_seq;
        self.pending.push(Delta {
            device: self.device.clone(),
            seq,
            items,
        });
        self.next_seq = next;
        Ok(())
    }

    pub fn pending(&self) -> Option<&Delta> {
        self.pending.first()
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// 确认并移除队首待发送批次。
    pub fn ack(&mut self, delta: &Delta) -> Result<(), JournalError> {
        let head = self.pending.first().ok_or(JournalError::EmptyQueue)?;
        if head != delta {
            return Err(JournalError::AckMismatch);
        }
        self.pending.remove(0);
        Ok(())
    }

    /// 接收对端增量：仅下一序号返回 true，最近重复返回 false，其余拒绝。
    pub fn receive(&mut self, delta: &Delta) -> Result<bool, JournalError> {
        delta.validate()?;
        let state = self
            .peers
            .get_mut(&delta.device)
            .ok_or(JournalError::UnknownPeer)?;
        if !state.trusted {
            return Err(JournalError::UntrustedPeer);
        }
        if state.cursor < u64::MAX && delta.seq == state.cursor + 1 {
            state.cursor = delta.seq;
            state.last_items.clone_from(&delta.items);
            return Ok(true);
        }
        if state.cursor > 0 && delta.seq == state.cursor {
            if state.last_items == delta.items {
                return Ok(false);
            }
            return Err(JournalError::SequenceConflict);
        }
        Err(JournalError::UnexpectedSequence)
    }
}

#[cfg(test)]
mod tests {
    use super::{Delta, Journal};

    const A: &str = "00000000-0000-4000-8000-000000000001";
    const B: &str = "00000000-0000-4000-8000-000000000002";
    const C: &str = "00000000-0000-4000-8000-000000000003";

    fn items(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn delta(device: &str, seq: u64, values: &[&str]) -> Delta {
        Delta {
            device: device.to_owned(),
            seq,
            items: items(values),
        }
    }

    #[test]
    fn new_accepts_only_canonical_lowercase_uuid_v4() {
        let journal = Journal::new(A).unwrap();
        assert_eq!(journal.device(), A);
        assert!(journal.peers().is_empty());
        assert!(journal.pending().is_none());
        assert_eq!(journal.pending_count(), 0);
        journal.validate().unwrap();

        for bad in [
            "",
            "00000000-0000-4000-8000-00000000000",
            "00000000-0000-4000-8000-0000000000011",
            "00000000-0000-1000-8000-000000000001",
            "00000000-0000-4000-0000-000000000001",
            "00000000-0000-4000-c000-000000000001",
            "00000000-0000-4000-8000-00000000000G",
            "000000000000-4000-8000-000000000001",
            "00000000-0000-4000-8000-00000000000A",
            "00000000-0000-4000-8000-000000000001 ",
        ] {
            assert!(Journal::new(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn delta_validate_enforces_identity_sequence_and_item_bounds() {
        delta(A, 1, &["hello"]).validate().unwrap();
        delta(A, 1, &[&"a".repeat(512)]).validate().unwrap();
        let multibyte = "é".repeat(256);
        assert_eq!(multibyte.len(), 512);
        delta(A, 1, &[&multibyte]).validate().unwrap();
        delta(A, 1, &["1", "2", "3", "4", "5", "6", "7", "8"])
            .validate()
            .unwrap();

        assert!(delta("not-a-uuid", 1, &["hello"]).validate().is_err());
        let with_hex = "abcdef00-0000-4000-8000-000000000001";
        delta(with_hex, 1, &["hello"]).validate().unwrap();
        assert!(delta(&with_hex.to_uppercase(), 1, &["hello"]).validate().is_err());
        assert!(delta(A, 0, &["hello"]).validate().is_err());
        assert!(delta(A, 1, &[]).validate().is_err());
        assert!(delta(A, 1, &["1", "2", "3", "4", "5", "6", "7", "8", "9"])
            .validate()
            .is_err());
        assert!(delta(A, 1, &[""]).validate().is_err());
        assert!(delta(A, 1, &[&"a".repeat(513)]).validate().is_err());
        assert!(delta(A, 1, &[&"é".repeat(257)]).validate().is_err());
        assert!(delta(A, 1, &["ok", ""]).validate().is_err());
    }

    #[test]
    fn revoke_keeps_cursor_and_blocks_automatic_restore() {
        let mut journal = Journal::new(A).unwrap();
        journal.pair(B).unwrap();
        assert_eq!(journal.peers(), vec![B.to_owned()]);
        assert_eq!(journal.next_for(B).unwrap(), 1);

        let first = delta(B, 1, &["one"]);
        assert!(journal.receive(&first).unwrap());
        assert_eq!(journal.next_for(B).unwrap(), 2);

        journal.revoke(B).unwrap();
        assert!(journal.peers().is_empty());
        assert!(journal.next_for(B).is_err());
        assert!(journal.receive(&delta(B, 2, &["two"])).is_err());
        assert!(journal.peers().is_empty());
        assert!(journal.next_for(B).is_err());

        journal.pair(B).unwrap();
        assert_eq!(journal.peers(), vec![B.to_owned()]);
        assert_eq!(journal.next_for(B).unwrap(), 2);
        assert!(!journal.receive(&first).unwrap());

        let second = delta(B, 2, &["two"]);
        assert!(journal.receive(&second).unwrap());
        assert!(!journal.receive(&second).unwrap());
        assert!(journal.receive(&delta(B, 2, &["other"])).is_err());
        assert_eq!(journal.next_for(B).unwrap(), 3);
    }

    #[test]
    fn pairing_is_explicit_bounded_and_idempotent() {
        let mut journal = Journal::new(A).unwrap();
        assert!(journal.pair(A).is_err());
        assert!(journal.pair("bad").is_err());
        assert!(journal.revoke(B).is_err());

        let mut ids = Vec::new();
        for index in 0..16u64 {
            let id = format!("00000000-0000-4000-8000-{:012x}", 0x100 + index);
            journal.pair(&id).unwrap();
            ids.push(id);
        }
        assert_eq!(journal.peers().len(), 16);
        journal.pair(&ids[0]).unwrap();
        assert_eq!(journal.peers().len(), 16);

        let extra = "00000000-0000-4000-8000-000000000200";
        assert!(journal.pair(extra).is_err());
        assert_eq!(journal.peers().len(), 16);

        journal.revoke(&ids[0]).unwrap();
        journal.revoke(&ids[0]).unwrap();
        assert_eq!(journal.peers().len(), 15);
        assert!(journal.pair(extra).is_err());
        assert_eq!(journal.peers().len(), 15);
        journal.pair(&ids[0]).unwrap();
        assert_eq!(journal.peers().len(), 16);
    }

    #[test]
    fn enqueue_keeps_fifo_offline_payload_stable_until_acked() {
        let mut journal = Journal::new(A).unwrap();
        journal.enqueue(items(&["one", "two"])).unwrap();
        journal.enqueue(items(&["three"])).unwrap();
        assert_eq!(journal.pending_count(), 2);

        let head = journal.pending().unwrap().clone();
        assert_eq!(
            head,
            Delta {
                device: A.to_owned(),
                seq: 1,
                items: items(&["one", "two"]),
            }
        );
        assert_eq!(journal.pending().unwrap(), &head);

        let encoded = serde_json::to_string(&journal).unwrap();
        let restored: Journal = serde_json::from_str(&encoded).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.pending(), Some(&head));
        assert_eq!(restored.pending_count(), 2);

        assert!(journal.ack(&delta(A, 2, &["three"])).is_err());
        assert!(journal.ack(&delta(A, 1, &["changed"])).is_err());
        assert_eq!(journal.pending_count(), 2);

        journal.ack(&head).unwrap();
        assert_eq!(journal.pending_count(), 1);
        let second = journal.pending().unwrap().clone();
        assert_eq!(second.seq, 2);
        journal.ack(&second).unwrap();
        assert!(journal.pending().is_none());
        assert!(journal.ack(&second).is_err());
    }

    #[test]
    fn invalid_enqueue_does_not_consume_sequence_or_queue() {
        let mut journal = Journal::new(A).unwrap();
        assert!(journal.enqueue(Vec::new()).is_err());
        assert!(journal.enqueue(items(&[""])).is_err());
        assert!(journal.enqueue(vec!["x".repeat(513)]).is_err());
        assert!(journal
            .enqueue((0..9).map(|index| format!("item {index}")).collect())
            .is_err());
        assert_eq!(journal.pending_count(), 0);
        journal.enqueue(items(&["ok"])).unwrap();
        assert_eq!(journal.pending().unwrap().seq, 1);
    }

    #[test]
    fn queue_is_bounded_to_64_batches() {
        let mut journal = Journal::new(A).unwrap();
        for index in 0..64u64 {
            journal.enqueue(vec![format!("batch {index}")]).unwrap();
        }
        assert_eq!(journal.pending_count(), 64);
        assert!(journal.enqueue(items(&["overflow"])).is_err());
        assert_eq!(journal.pending_count(), 64);

        let head = journal.pending().unwrap().clone();
        assert_eq!(head.seq, 1);
        journal.ack(&head).unwrap();
        journal.enqueue(items(&["65"])).unwrap();
        assert_eq!(journal.pending_count(), 64);
        assert_eq!(journal.pending().unwrap().seq, 2);
    }

    #[test]
    fn sequence_overflow_is_rejected_without_mutation() {
        let mut journal: Journal = serde_json::from_value(serde_json::json!({
            "device": A,
            "next_seq": u64::MAX,
            "pending": [],
            "peers": {}
        }))
        .unwrap();
        journal.validate().unwrap();
        assert!(journal.enqueue(items(&["overflow"])).is_err());
        assert_eq!(journal.pending_count(), 0);
        assert_eq!(journal.validate(), Ok(()));
        assert_eq!(
            serde_json::to_value(&journal).unwrap()["next_seq"],
            serde_json::json!(u64::MAX)
        );

        let mut edge: Journal = serde_json::from_value(serde_json::json!({
            "device": A,
            "next_seq": u64::MAX - 1,
            "pending": [],
            "peers": {}
        }))
        .unwrap();
        edge.validate().unwrap();
        edge.enqueue(items(&["last"])).unwrap();
        assert_eq!(edge.pending().unwrap().seq, u64::MAX - 1);
        edge.validate().unwrap();
        assert!(edge.enqueue(items(&["overflow"])).is_err());
        assert_eq!(edge.pending_count(), 1);
    }

    #[test]
    fn receive_accepts_next_dedupes_latest_and_rejects_conflicts_or_gaps() {
        let mut journal = Journal::new(A).unwrap();
        journal.pair(B).unwrap();

        let first = delta(B, 1, &["alpha"]);
        assert!(journal.receive(&delta(B, 2, &["beta"])).is_err());
        assert_eq!(journal.next_for(B).unwrap(), 1);
        assert!(journal.receive(&first).unwrap());
        assert!(!journal.receive(&first).unwrap());
        assert!(journal.receive(&delta(B, 1, &["different"])).is_err());
        assert_eq!(journal.next_for(B).unwrap(), 2);

        let second = delta(B, 2, &["beta"]);
        assert!(journal.receive(&second).unwrap());
        assert!(!journal.receive(&second).unwrap());
        assert!(journal.receive(&first).is_err());
        assert!(journal.receive(&delta(B, 2, &["changed"])).is_err());
        assert!(journal.receive(&delta(B, 4, &["gamma"])).is_err());
        assert_eq!(journal.next_for(B).unwrap(), 3);
    }

    #[test]
    fn receive_requires_trusted_peer_and_valid_delta() {
        let mut journal = Journal::new(A).unwrap();
        assert!(journal.receive(&delta(B, 1, &["x"])).is_err());
        journal.pair(B).unwrap();
        assert!(journal.receive(&delta(B, 0, &["x"])).is_err());
        assert!(journal.receive(&delta(B, 1, &[])).is_err());
        assert!(journal.receive(&delta(B, 1, &[""])).is_err());
        assert!(journal.receive(&delta("bad", 1, &["x"])).is_err());
        assert_eq!(journal.next_for(B).unwrap(), 1);

        assert!(journal.receive(&delta(B, 1, &["x"])).unwrap());
        journal.revoke(B).unwrap();
        assert!(journal.receive(&delta(B, 2, &["y"])).is_err());
        assert!(journal.next_for(B).is_err());
    }

    #[test]
    fn two_devices_append_independent_streams_without_overwrite() {
        let mut a = Journal::new(A).unwrap();
        let mut b = Journal::new(B).unwrap();
        a.pair(B).unwrap();
        b.pair(A).unwrap();

        a.enqueue(items(&["from a", "a1"])).unwrap();
        b.enqueue(items(&["from b"])).unwrap();
        let a_first = a.pending().unwrap().clone();
        let b_first = b.pending().unwrap().clone();
        assert_eq!(a_first.seq, 1);
        assert_eq!(b_first.seq, 1);
        assert_eq!(a_first.device, A);
        assert_eq!(b_first.device, B);

        assert!(b.receive(&a_first).unwrap());
        assert!(a.receive(&b_first).unwrap());
        a.ack(&a_first).unwrap();
        b.ack(&b_first).unwrap();

        a.enqueue(items(&["a2"])).unwrap();
        b.enqueue(items(&["b2"])).unwrap();
        let a_second = a.pending().unwrap().clone();
        let b_second = b.pending().unwrap().clone();
        assert_eq!(a_second.seq, 2);
        assert_eq!(b_second.seq, 2);
        assert!(b.receive(&a_second).unwrap());
        assert!(a.receive(&b_second).unwrap());
        assert_eq!(a.next_for(B).unwrap(), 3);
        assert_eq!(b.next_for(A).unwrap(), 3);
        assert!(b.receive(&a_first).is_err());
        assert!(a.pending().is_some());
        assert!(b.pending().is_some());
    }

    #[test]
    fn serialized_state_roundtrips_and_validate_rejects_corruption() {
        let mut journal = Journal::new(A).unwrap();
        journal.pair(B).unwrap();
        journal.pair(C).unwrap();
        journal.enqueue(items(&["one"])).unwrap();
        journal.enqueue(items(&["two"])).unwrap();
        assert!(journal.receive(&delta(B, 1, &["peer"])).unwrap());
        journal.revoke(C).unwrap();

        let encoded = serde_json::to_string(&journal).unwrap();
        let restored: Journal = serde_json::from_str(&encoded).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored, journal);
        assert_eq!(restored.device(), A);
        assert_eq!(restored.peers(), vec![B.to_owned()]);
        assert_eq!(restored.next_for(B).unwrap(), 2);
        assert!(restored.next_for(C).is_err());
        assert_eq!(restored.pending_count(), 2);

        let valid = serde_json::to_value(&journal).unwrap();

        let mut bad = valid.clone();
        bad["device"] = serde_json::json!("bad");
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["next_seq"] = serde_json::json!(0);
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["pending"][0]["seq"] = serde_json::json!(9);
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["pending"][0]["device"] = serde_json::json!(B);
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["pending"][0]["items"] = serde_json::json!([]);
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["peers"][B]["cursor"] = serde_json::json!(0);
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["peers"][B]["last_items"] = serde_json::json!([]);
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["peers"]["not-a-peer"] = valid["peers"][B].clone();
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["peers"][A] =
            serde_json::json!({"trusted": true, "cursor": 0, "last_items": []});
        assert!(serde_json::from_value::<Journal>(bad)
            .unwrap()
            .validate()
            .is_err());

        let mut bad = valid.clone();
        bad["peers"][B]["cursor"] = serde_json::json!(u64::MAX);
        bad["peers"][B]["last_items"] = serde_json::json!(["peer"]);
        let edge = serde_json::from_value::<Journal>(bad).unwrap();
        edge.validate().unwrap();
        assert!(edge.next_for(B).is_err());

        let mut many = valid.clone();
        let mut peers = serde_json::Map::new();
        for index in 0..17u64 {
            let id = format!("00000000-0000-4000-8000-{:012x}", 0x100 + index);
            peers.insert(
                id,
                serde_json::json!({"trusted": true, "cursor": 0, "last_items": []}),
            );
        }
        many["peers"] = serde_json::Value::Object(peers);
        assert!(serde_json::from_value::<Journal>(many)
            .unwrap()
            .validate()
            .is_err());

        let mut many_pending = valid.clone();
        let pending = (1..=65u64)
            .map(|seq| serde_json::json!({"device": A, "seq": seq, "items": ["x"]}))
            .collect::<Vec<_>>();
        many_pending["next_seq"] = serde_json::json!(66);
        many_pending["pending"] = serde_json::Value::Array(pending);
        assert!(serde_json::from_value::<Journal>(many_pending)
            .unwrap()
            .validate()
            .is_err());
    }
}
