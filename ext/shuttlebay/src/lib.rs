use std::{fmt::Display, sync::OnceLock};

use magnus::{
    Error, ExceptionClass, Module, Object, RClass, RModule, Ruby, Value, function, method,
    value::{Opaque, ReprValue},
};

macro_rules! ensure {
    ($ruby:expr, $cond:expr, $($message:tt)+) => {
        if !$cond {
            return Err($crate::protocol_error($ruby, format!($($message)+)));
        }
    };
}

mod codec;
mod headers;
mod interned;
mod link;

use codec::Codec;

/// Every Ruby object the engine keeps, resolved once at load and pinned.
struct Loaded {
    engine: Opaque<RModule>,
    protocol_error: Opaque<ExceptionClass>,
    string_io: Opaque<RClass>,
    /// `Shuttlebay::Engine::NULL_INPUT`, the `rack.input` of every bodiless
    /// request
    null_input: Opaque<Value>,
}

static LOADED: OnceLock<Loaded> = OnceLock::new();

fn loaded(ruby: &Ruby) -> Result<&'static Loaded, Error> {
    LOADED.get().ok_or_else(|| Error::new(ruby.exception_load_error(), "shuttlebay is not loaded"))
}

fn pin<T: ReprValue>(ruby: &Ruby, value: T) -> Opaque<T> {
    ruby.gc_register_mark_object(value);
    value.into()
}

pub(crate) fn protocol_error(ruby: &Ruby, message: impl Into<String>) -> Error {
    match loaded(ruby) {
        Ok(loaded) => Error::new(ruby.get_inner(loaded.protocol_error), message.into()),
        Err(unloaded) => unloaded,
    }
}

pub(crate) trait OrProtocolError<T> {
    fn or_protocol_error(self, ruby: &Ruby) -> Result<T, Error>;
}

impl<T, E: Display> OrProtocolError<T> for Result<T, E> {
    fn or_protocol_error(self, ruby: &Ruby) -> Result<T, Error> {
        self.map_err(|error| protocol_error(ruby, error.to_string()))
    }
}

pub(crate) fn spool_file(ruby: &Ruby) -> Result<Value, Error> {
    ruby.get_inner(loaded(ruby)?.engine).funcall("spool_file", ())
}

pub(crate) fn null_input(ruby: &Ruby) -> Result<Value, Error> {
    Ok(ruby.get_inner(loaded(ruby)?.null_input))
}

pub(crate) fn string_io(ruby: &Ruby) -> Result<RClass, Error> {
    Ok(ruby.get_inner(loaded(ruby)?.string_io))
}

#[magnus::init(name = "shuttlebay")]
fn init(ruby: &Ruby) -> Result<(), Error> {
    ruby.require("stringio")?;

    let shuttlebay = ruby.define_module("Shuttlebay")?;
    let engine = shuttlebay.define_module("Engine")?;
    engine.const_set("VERSION", env!("CARGO_PKG_VERSION"))?;
    engine.const_set("SPOOL_THRESHOLD", codec::SPOOL_THRESHOLD)?;
    engine.const_set("PROTOCOL_VERSION", mothership_docking_protocol::VERSION)?;
    engine.const_set("HAUL_CHUNK_LEN", mothership_docking_protocol::HAUL_CHUNK_LEN)?;

    let loaded = Loaded {
        engine: pin(ruby, engine),
        protocol_error: pin(
            ruby,
            engine.define_error("ProtocolError", ruby.exception_standard_error())?,
        ),
        string_io: pin(ruby, ruby.class_object().const_get("StringIO")?),
        null_input: pin(ruby, engine.const_get("NULL_INPUT")?),
    };
    LOADED.get_or_init(|| loaded);

    let codec = engine.define_class("Codec", ruby.class_object())?;
    codec.define_singleton_method("new", function!(Codec::new, 0))?;
    codec.define_method("dock", method!(Codec::dock, 3))?;
    codec.define_method("read_request", method!(Codec::read_request, 2))?;
    codec.define_method("reply", method!(Codec::reply, -1))?;
    codec.define_method("reply_whole", method!(Codec::reply_whole, 4))?;
    codec.define_method("write", method!(Codec::write, 2))?;
    codec.define_method("flush", method!(Codec::flush, 1))?;
    codec.define_method("finish", method!(Codec::finish, 1))?;
    codec.define_method("ready", method!(Codec::ready, 1))?;
    codec.define_method("tunnel_read", method!(Codec::tunnel_read, 1))?;
    codec.define_method("tunnel_write", method!(Codec::tunnel_write, 2))?;
    codec.define_method("tunnel_close", method!(Codec::tunnel_close, 1))?;
    codec.define_method("request_id", method!(Codec::request_id, 0))?;
    Ok(())
}
