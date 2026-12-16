//! Transport boundary for supervised execution.
//!
//! No live transport implementation is provided.
//!
//! Implementations must make at most one submission attempt per call.
//! They must not automatically retry POST requests.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportMode {
    Simulator,
    Live,
}

#[derive(Debug)]
pub struct HttpReply {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportFailure {
    Timeout,
    Connection,
    ResponseRead,
}

pub trait SubmissionTransport {
    fn mode(&self) -> TransportMode;

    /// A future live implementation must bound response reads and
    /// disable application and HTTP-client submission retries.
    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure>;
}
