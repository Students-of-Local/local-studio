#![expect(dead_code, reason = "each smoke uses its own part of the shared harness")]

pub(crate) mod daemon;
pub(crate) mod history;
pub(crate) mod live;
pub(crate) mod mcp;
pub(crate) mod real_model;
pub(crate) mod scratch;
pub(crate) mod session;
pub(crate) mod transcript;
