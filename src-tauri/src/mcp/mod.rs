//! MCP server: sandboxed UI file tools plus privacy-preserving data
//! inspection, served over a local socket (for the stdio bridge) and
//! Streamable HTTP on loopback.

pub mod http;
pub mod socket;
pub mod tools;

pub use tools::NotesMcp;

/// Teaches connected agents the app's contract. Sent as the server
/// `instructions` and exposed as the `ui://guidelines` resource.
pub const GUIDELINES: &str = include_str!("guidelines.md");
pub const GUIDELINES_URI: &str = "ui://guidelines";
