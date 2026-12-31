//! Frozen, interned Strings for env keys and a few fixed CGI values, so each
//! request's env reuses them instead of allocating one String per param.
//!
//! The table only grows, and only up to [`CAPACITY`] entries per kind: header
//! names reach it from clients, and past the cap a name gets a fresh String,
//! as without the table. Every interned String is pinned, since the table is
//! outside Ruby's heap: compaction would move a String it points at. It holds
//! no lock while it calls into Ruby, since a Ruby call can switch threads and
//! another thread's lookup would then deadlock.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use magnus::{RString, Ruby, value::Opaque};

const CAPACITY: usize = 1024;

#[derive(Default)]
struct Table {
    /// Env keys: UTF-8 when the name is, binary otherwise
    keys: HashMap<Box<[u8]>, Opaque<RString>>,
    /// Env values: binary, like every other param value
    values: HashMap<Box<[u8]>, Opaque<RString>>,
}

#[derive(Clone, Copy)]
enum Kind {
    Key,
    Value,
}

impl Table {
    const fn strings(&mut self, kind: Kind) -> &mut HashMap<Box<[u8]>, Opaque<RString>> {
        match kind {
            Kind::Key => &mut self.keys,
            Kind::Value => &mut self.values,
        }
    }
}

static TABLE: LazyLock<Mutex<Table>> = LazyLock::new(Mutex::default);

/// The env key for a param name.
pub fn key(ruby: &Ruby, name: &[u8]) -> RString {
    intern(ruby, Kind::Key, name)
}

/// A shared, frozen param value.
pub fn value(ruby: &Ruby, value: &[u8]) -> RString {
    intern(ruby, Kind::Value, value)
}

fn intern(ruby: &Ruby, kind: Kind, bytes: &[u8]) -> RString {
    if let Some(found) = lock().strings(kind).get(bytes) {
        return ruby.get_inner(*found);
    }

    let binary = || ruby.enc_interned_str(bytes, ruby.ascii8bit_encoding());
    let interned = match kind {
        Kind::Key => {
            std::str::from_utf8(bytes).map_or_else(|_| binary(), |name| ruby.interned_str(name))
        }
        Kind::Value => binary(),
    };

    let mut table = lock();
    let strings = table.strings(kind);
    if strings.len() >= CAPACITY || strings.contains_key(bytes) {
        return interned;
    }
    strings.insert(bytes.into(), Opaque::from(interned));
    drop(table);
    ruby.gc_register_mark_object(interned);
    interned
}

/// The table holds plain maps that stay consistent even if a holder
/// panicked, so a poisoned lock is still safe to use.
fn lock() -> std::sync::MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(PoisonError::into_inner)
}
