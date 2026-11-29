//! Capabilities: the kernel's security model.
//!
//! Nothing in Aevora is reachable by name. A task can use an object only
//! through a *handle* in its own capability space, and only with the rights
//! that handle carries. Rights can be narrowed when a handle is duplicated,
//! never widened, and handles move between tasks only inside IPC messages,
//! when the sender holds the TRANSFER right. This is the same idea as the
//! app permissions in Aevora OS, enforced at the bottom of the system.
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicU64, Ordering};

use spin::Mutex;

/// What a handle allows. Combine with `|`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Rights(u8);

impl Rights {
    pub const NONE: Rights = Rights(0);
    /// Receive messages from a channel.
    pub const READ: Rights = Rights(1);
    /// Send messages to a channel.
    pub const WRITE: Rights = Rights(2);
    /// Make another handle to the same object (with equal or fewer rights).
    pub const DUPLICATE: Rights = Rights(4);
    /// Give this handle to another task inside a message.
    pub const TRANSFER: Rights = Rights(8);
    pub const ALL: Rights = Rights(15);

    /// From the low four bits of a number (as passed by a system call).
    pub const fn from_bits(bits: u64) -> Rights {
        Rights((bits & 15) as u8)
    }

    pub const fn contains(self, other: Rights) -> bool {
        self.0 & other.0 == other.0
    }
}

impl core::ops::BitOr for Rights {
    type Output = Rights;
    fn bitor(self, rhs: Rights) -> Rights {
        Rights(self.0 | rhs.0)
    }
}

impl fmt::Debug for Rights {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let flags = [(Rights::READ, 'r'), (Rights::WRITE, 'w'), (Rights::DUPLICATE, 'd'), (Rights::TRANSFER, 't')];
        for (r, c) in flags {
            write!(f, "{}", if self.contains(r) { c } else { '-' })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapError {
    /// The handle doesn't exist in this capability space.
    InvalidHandle,
    /// The handle exists but lacks a right the operation needs.
    MissingRights { needed: Rights, held: Rights },
    /// Asked to widen rights on duplicate.
    RightsEscalation,
    /// The channel has no message waiting.
    Empty,
    /// The channel is full.
    Full,
    /// Wrong kind of object for this operation.
    WrongType,
}

impl fmt::Display for CapError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            CapError::InvalidHandle => write!(f, "no such handle"),
            CapError::MissingRights { needed, held } => write!(f, "missing rights: needs {needed:?}, handle has {held:?}"),
            CapError::RightsEscalation => write!(f, "a duplicate can't have more rights than the original"),
            CapError::Empty => write!(f, "no message waiting"),
            CapError::Full => write!(f, "channel is full"),
            CapError::WrongType => write!(f, "wrong kind of object"),
        }
    }
}

pub type Handle = u32;

static NEXT_OBJECT: AtomicU64 = AtomicU64::new(1);

/// A one-way message queue. Messages carry bytes and, optionally, capabilities.
pub struct Channel {
    pub id: u64,
    pub name: String,
    queue: Mutex<VecDeque<Message>>,
    capacity: usize,
}

pub struct Message {
    pub data: Vec<u8>,
    caps: Vec<Capability>,
}

impl Channel {
    pub fn new(name: &str, capacity: usize) -> Arc<Channel> {
        Arc::new(Channel {
            id: NEXT_OBJECT.fetch_add(1, Ordering::Relaxed),
            name: name.into(),
            queue: Mutex::new(VecDeque::new()),
            capacity,
        })
    }

    pub fn pending(&self) -> usize {
        self.queue.lock().len()
    }
}

#[derive(Clone)]
pub enum Object {
    Channel(Arc<Channel>),
    /// The text console. Needed (with WRITE) to print anything.
    Console,
}

impl Object {
    pub fn describe(&self) -> String {
        match self {
            Object::Channel(c) => alloc::format!("channel #{} \"{}\" ({} waiting)", c.id, c.name, c.pending()),
            Object::Console => "console".into(),
        }
    }
}

#[derive(Clone)]
pub struct Capability {
    pub object: Object,
    pub rights: Rights,
}

/// One task's set of handles.
#[derive(Default)]
pub struct CapSpace {
    slots: BTreeMap<Handle, Capability>,
    next: Handle,
}

impl CapSpace {
    pub fn new() -> Self {
        CapSpace { slots: BTreeMap::new(), next: 1 }
    }

    pub fn insert(&mut self, cap: Capability) -> Handle {
        let h = self.next;
        self.next += 1;
        self.slots.insert(h, cap);
        h
    }

    /// Put a capability at a chosen handle number (for fixed conventions).
    pub fn insert_at(&mut self, h: Handle, cap: Capability) -> bool {
        if self.slots.contains_key(&h) {
            return false;
        }
        self.slots.insert(h, cap);
        self.next = self.next.max(h + 1);
        true
    }

    fn get(&self, h: Handle, needed: Rights) -> Result<&Capability, CapError> {
        let cap = self.slots.get(&h).ok_or(CapError::InvalidHandle)?;
        if !cap.rights.contains(needed) {
            return Err(CapError::MissingRights { needed, held: cap.rights });
        }
        Ok(cap)
    }

    /// A new handle to the same object, with `rights` ⊆ the original's.
    pub fn duplicate(&mut self, h: Handle, rights: Rights) -> Result<Handle, CapError> {
        let cap = self.get(h, Rights::DUPLICATE)?;
        if !cap.rights.contains(rights) {
            return Err(CapError::RightsEscalation);
        }
        let copy = Capability { object: cap.object.clone(), rights };
        Ok(self.insert(copy))
    }

    pub fn close(&mut self, h: Handle) -> Result<(), CapError> {
        self.slots.remove(&h).map(|_| ()).ok_or(CapError::InvalidHandle)
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn rights(&self, h: Handle) -> Option<Rights> {
        self.slots.get(&h).map(|c| c.rights)
    }

    pub fn list(&self) -> impl Iterator<Item = (Handle, &Capability)> {
        self.slots.iter().map(|(h, c)| (*h, c))
    }

    fn channel(&self, h: Handle, needed: Rights) -> Result<Arc<Channel>, CapError> {
        match &self.get(h, needed)?.object {
            Object::Channel(c) => Ok(c.clone()),
            _ => Err(CapError::WrongType),
        }
    }

    /// The channel behind a readable handle (to wait on it without receiving).
    pub fn readable_channel(&self, h: Handle) -> Result<Arc<Channel>, CapError> {
        self.channel(h, Rights::READ)
    }

    /// Check that `h` is the console with the WRITE right.
    pub fn console(&self, h: Handle) -> Result<(), CapError> {
        match &self.get(h, Rights::WRITE)?.object {
            Object::Console => Ok(()),
            _ => Err(CapError::WrongType),
        }
    }

    /// Send bytes, moving the `transfer` handles out of this space into the message.
    pub fn send(&mut self, h: Handle, data: &[u8], transfer: &[Handle]) -> Result<(), CapError> {
        let channel = self.channel(h, Rights::WRITE)?;
        for &t in transfer {
            self.get(t, Rights::TRANSFER)?;
            if t == h {
                return Err(CapError::WrongType);
            }
        }
        let mut q = channel.queue.lock();
        if q.len() >= channel.capacity {
            return Err(CapError::Full);
        }
        // Checks passed: now move the capabilities (all or nothing).
        let caps = transfer.iter().map(|t| self.slots.remove(t).expect("checked above")).collect();
        q.push_back(Message { data: data.into(), caps });
        crate::task::notify();
        Ok(())
    }

    /// Receive the next message; transferred capabilities get new handles here.
    pub fn recv(&mut self, h: Handle) -> Result<(Vec<u8>, Vec<Handle>), CapError> {
        let channel = self.channel(h, Rights::READ)?;
        let msg = channel.queue.lock().pop_front().ok_or(CapError::Empty)?;
        let handles = msg.caps.into_iter().map(|c| self.insert(c)).collect();
        Ok((msg.data, handles))
    }
}

/// Create a channel and return a handle with all rights to it.
pub fn create_channel(space: &mut CapSpace, name: &str) -> Handle {
    space.insert(Capability { object: Object::Channel(Channel::new(name, 64)), rights: Rights::ALL })
}
