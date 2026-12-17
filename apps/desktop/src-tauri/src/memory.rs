//! In-process, per-pairing history. Never serialize turns, images, or dialogue IDs.
use std::{collections::VecDeque, sync::Arc};
use uuid::Uuid;
use zeroize::Zeroizing;

pub fn expiry(now: u64, minutes: u32) -> u64 {
    if minutes == 0 {
        u64::MAX
    } else {
        now.saturating_add(u64::from(minutes) * 60)
    }
}
const MAX_CHATS: usize = 6;
const MAX_TURNS: usize = 12;
const MAX_CHARS: usize = 24_000;
pub const GONE: &str = "这段对话已过期或已清除。请新开一轮 Siri 或重新拍摄。";
pub const NO_PHOTO: &str =
    "这次没有收到照片或可用的识图记录。请重新打开视觉智能，拍摄后点「询问」。";

pub struct Turn {
    pub question: Zeroizing<String>,
    pub answer: Zeroizing<String>,
    chars: usize,
}
impl Turn {
    pub fn new(question: String, answer: String) -> Self {
        let chars = question.chars().count() + answer.chars().count();
        Self {
            question: Zeroizing::new(question),
            answer: Zeroizing::new(answer),
            chars,
        }
    }
}

pub type Photo = Arc<Zeroizing<String>>;
#[derive(Clone)]
pub struct Chat {
    pub id: Uuid,
    // Some clients already supply a session in the first URL. Keep the wire
    // value alongside our key so both sides can continue the same conversation.
    pub wire: Option<String>,
    pub last_choice: Option<Uuid>,
    pub sequence: u32,
    pub writing: bool,
    pub visual: bool,
    pub turns: VecDeque<Arc<Turn>>,
    pub photo: Option<Photo>,
    pub deadline: u64,
    pub photo_deadline: u64,
    pub text_minutes: u32,
}
impl Chat {
    pub fn name(&self) -> String {
        self.wire
            .clone()
            .unwrap_or_else(|| format!("sess_{}", self.id))
    }
    pub fn new(writing: bool) -> Self {
        Self {
            id: Uuid::new_v4(),
            wire: None,
            last_choice: None,
            sequence: 0,
            writing,
            visual: false,
            turns: VecDeque::new(),
            photo: None,
            deadline: 0,
            photo_deadline: 0,
            text_minutes: 60,
        }
    }
    pub fn set_photo(&mut self, photo: Option<Photo>, now: u64, minutes: u32) {
        self.photo = photo;
        self.visual = true;
        self.photo_deadline = expiry(now, minutes);
    }
    pub fn push(&mut self, question: String, answer: String, now: u64) {
        self.sequence = self.sequence.saturating_add(1);
        let turn = Turn::new(question, answer);
        self.turns.push_back(Arc::new(turn));
        let mut total = self.turns.iter().map(|t| t.chars).sum::<usize>();
        while self.turns.len() > MAX_TURNS || total > MAX_CHARS {
            if let Some(old) = self.turns.pop_front() {
                total -= old.chars
            } else {
                break;
            }
        }
        self.deadline = expiry(now, self.text_minutes);
    }
}
fn wire_uuid(value: &str, prefix: &str) -> Option<Uuid> {
    let lower = value.to_ascii_lowercase();
    Uuid::try_parse(lower.strip_prefix(prefix).unwrap_or(&lower)).ok()
}

#[derive(Default)]
pub struct Memory {
    chats: VecDeque<Chat>,
    // Clearing memory must also prevent a pending answer from putting a deleted chat back.
    pub generation: u64,
}
impl Memory {
    pub fn clear(&mut self) {
        self.chats.clear();
        self.generation = self.generation.wrapping_add(1);
    }
    pub fn prune(&mut self, now: u64) {
        self.chats.retain(|c| c.deadline > now);
        for c in &mut self.chats {
            if c.photo_deadline <= now {
                c.photo = None;
            }
        }
    }
    pub fn stats(&self, now: u64) -> (usize, usize, u64) {
        let active = || self.chats.iter().filter(|c| c.deadline > now);
        (
            active().count(),
            active().map(|c| c.turns.len()).sum(),
            active()
                .filter(|c| c.photo.is_some() && c.photo_deadline > now)
                .map(|c| c.deadline.min(c.photo_deadline))
                .max()
                .unwrap_or(0),
        )
    }
    pub fn begin(
        &mut self,
        session: Option<&str>,
        previous: Option<&str>,
        writing: bool,
        fresh_image: bool,
        now: u64,
    ) -> Result<Chat, &'static str> {
        self.prune(now);
        let key = session.filter(|s| *s != "new");
        if key.is_some_and(|s| {
            s.is_empty()
                || s.len() > 128
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }) {
            return Err(GONE);
        }
        // Apple can use a prefixed or plain UUID, or continue by previous_choice_id.
        // Never use the most recent photo from another conversation as a fallback.
        let by_path = key.and_then(|s| {
            let id = wire_uuid(s, "sess_");
            self.chats.iter().find(|c| {
                c.writing == writing
                    && (c.wire.as_deref() == Some(s)
                        || id.is_some_and(|id| {
                            c.id == id
                                || c.wire.as_deref().and_then(|k| wire_uuid(k, "sess_")) == Some(id)
                        }))
            })
        });
        let by_choice = previous
            .and_then(|s| wire_uuid(s, "choice_"))
            .and_then(|id| {
                self.chats
                    .iter()
                    .find(|c| c.writing == writing && c.last_choice == Some(id))
            });
        if let (Some(a), Some(b)) = (by_path, by_choice)
            && a.id != b.id
        {
            return Err("这次追问的会话和上一条回答不匹配，请重新提问。");
        }
        if let Some(c) = by_path.or(by_choice) {
            let mut chat = c.clone();
            if by_path.is_none() && key.is_some() {
                chat.wire = key.map(str::to_owned);
            }
            return Ok(chat);
        }
        if !fresh_image && (key.is_some() || previous.is_some()) {
            return Err(GONE);
        }
        let mut chat = Chat::new(writing);
        chat.wire = key.map(str::to_owned);
        Ok(chat)
    }
    pub fn forget(&mut self, id: Uuid) {
        self.chats.retain(|c| c.id != id);
    }
    pub fn commit(&mut self, chat: Chat, generation: u64, now: u64) {
        if self.generation != generation {
            return;
        }
        self.prune(now);
        self.forget(chat.id);
        if chat.deadline <= now || (chat.turns.is_empty() && chat.photo.is_none()) {
            return;
        }
        self.chats.push_back(chat);
        self.prune(now);
        while self.chats.len() > MAX_CHATS {
            self.chats.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(history: &mut Memory, q: &str, now: u64) -> String {
        let mut c = history.begin(Some("new"), None, false, false, now).unwrap();
        c.push(q.into(), "reply".into(), now);
        let key = c.name();
        history.commit(c, history.generation, now);
        key
    }
    #[test]
    fn isolation_expiry_and_capacity() {
        let mut m = Memory::default();
        let first = sample(&mut m, "red", 1);
        let second = sample(&mut m, "green", 2);
        assert!(
            m.begin(Some("sess_missing"), None, false, false, 2)
                .is_err()
        );
        assert!(m.begin(Some(&first), None, true, false, 2).is_err());
        assert_eq!(
            m.begin(Some(&first), None, false, false, 2).unwrap().turns[0]
                .question
                .as_str(),
            "red"
        );
        assert_eq!(
            m.begin(Some(&second), None, false, false, 2).unwrap().turns[0]
                .question
                .as_str(),
            "green"
        );
        assert!(
            m.begin(None, None, false, false, 2)
                .unwrap()
                .turns
                .is_empty()
        );
        for _ in 0..5 {
            sample(&mut m, "more", 3);
        }
        assert_eq!(m.stats(3).0, 6);
        assert!(m.begin(Some(&first), None, false, false, 3).is_err());
        m.prune(3603);
        assert_eq!(m.stats(3603), (0, 0, 0));
    }
    #[test]
    fn photo_expiry_never_slides_and_forgetting_wins_against_inflight_work() {
        let mut m = Memory::default();
        let mut c = Chat::new(false);
        c.set_photo(Some(Arc::new(Zeroizing::new("sample".to_owned()))), 10, 2);
        c.push("look".to_owned(), "red".to_owned(), 14);
        c.push("again".to_owned(), "red".to_owned(), 125);
        assert_eq!(c.photo_deadline, 130);
        let generation = m.generation;
        m.commit(c.clone(), generation, 125);
        assert_eq!(m.stats(129), (1, 2, 130));
        assert!(
            m.begin(Some(&c.name()), None, false, false, 130)
                .unwrap()
                .photo
                .is_none()
        );
        m.clear();
        m.commit(c, generation, 126);
        assert_eq!(m.stats(126), (0, 0, 0));
    }
    #[test]
    fn bounded_complete_exchanges_and_single_use() {
        let mut c = Chat::new(false);
        c.set_photo(None, 1, 2);
        for i in 1..=20 {
            c.push(format!("{i}"), "yes".into(), i);
        }
        assert_eq!(c.turns.len(), 12);
        assert_eq!(c.turns[0].question.as_str(), "9");
        assert!(c.photo.is_none() && c.visual);
        c.push("a".into(), "字".repeat(23999), 25);
        assert_eq!(c.turns.len(), 1);
    }
}
