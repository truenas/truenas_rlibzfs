// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod error;
/// Entry points for the targets in `fuzz/`.
#[cfg(feature = "__fuzz")]
pub mod fuzz;
mod guid;
pub(crate) mod header;
pub(crate) mod inflate;
mod local;
pub(crate) mod progress;
pub(crate) mod recv;
mod resume;
pub(crate) mod send;
pub(crate) mod stream;

pub use error::{ReplicationError, StreamError, TokenError};
pub use local::{LocalReplicateArgs, LocalStream, ReplicationCancel};
pub use progress::{SendProgress, SendStatus};
pub use recv::{PropertyNotReceived, ReceiveArgs, ReceiveSummary};
pub use resume::{ResumeSendArgs, ResumeStream, ResumeToken};
pub use send::{SendArgs, SendStream};
