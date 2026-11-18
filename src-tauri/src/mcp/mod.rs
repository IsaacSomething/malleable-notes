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

/// Whether a client's token is the app's (`mcp-token`). Both transports ask for it: HTTP as a
/// bearer token, the local socket as its first line. Takes the same time however much matches.
pub(crate) fn token_matches(given: &str, expected: &str) -> bool {
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use super::token_matches;

    #[test]
    fn token_compare() {
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abd", "abc"));
        assert!(!token_matches("ab", "abc"));
        assert!(!token_matches("", "abc"));
    }
}
