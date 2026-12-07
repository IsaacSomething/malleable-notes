//! What an AI that may not read the notes is given of two things that come from the running app:
//! the page's error messages, and the names of kinds and fields in the data. Both can carry note
//! text (a thrown error quotes what it was handed; the page chooses what to call a field), so what
//! gets through is limited to errors the JavaScript engine words itself, places in the interface's
//! files, and words that are already in those files, which that AI can read anyway.
//!
//! This keeps note text from being copied back. It can't stop an AI that sets out to smuggle it a
//! little at a time, in which errors happen and where: it writes code that runs next to the notes.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{Map, Value};

use crate::jail;

/// Follows a result in which something was hidden.
pub const HIDDEN_NOTE: &str = "\n(Some of the error text is hidden: the user has not allowed this AI to read their notes, and \
error messages can contain them. If what is shown is not enough, ask the user to allow it under AI settings, Your notes.)";

const HIDDEN: &str = "(message hidden)";

/// The kinds of report `bootstrap.js` sends. Anything else is called "Error".
const REPORTS: [&str; 6] = ["RuntimeError", "UnhandledPromise", "ConsoleError", "ConsoleWarn", "ResourceError", "CSPViolation"];

const ERROR_TYPES: [&str; 7] = ["TypeError", "ReferenceError", "SyntaxError", "RangeError", "EvalError", "URIError", "Error"];

/// Fixed words in front of a message.
const LEADS: [&str; 3] = ["Alpine Expression Error: ", "Uncaught (in promise) ", "Uncaught "];

/// Messages the engine words around one name from the code.
const AROUND_A_NAME: [(&str, &str); 11] = [
    ("", " is not defined"),
    ("", " is not a function"),
    ("", " is not a constructor"),
    ("", " is not iterable"),
    ("Cannot read properties of undefined (reading '", "')"),
    ("Cannot read properties of null (reading '", "')"),
    ("Cannot set properties of undefined (setting '", "')"),
    ("Cannot set properties of null (setting '", "')"),
    ("Cannot access '", "' before initialization"),
    ("Identifier '", "' has already been declared"),
    ("Unexpected identifier '", "'"),
];

/// Messages with nothing of the page's own in them.
const FIXED: [&str; 15] = [
    "Script error.",
    "Unexpected end of input",
    "Invalid or unexpected token",
    "missing ) after argument list",
    "Unexpected identifier",
    "Unexpected strict mode reserved word",
    "Unexpected reserved word",
    "Unexpected number",
    "Unexpected string",
    "Unexpected template string",
    "Illegal return statement",
    "Missing initializer in const declaration",
    "Assignment to constant variable.",
    "Maximum call stack size exceeded",
    "Unterminated template literal",
];

/// The interface's own files (not the libraries in `vendor/`), which every AI may read. The page
/// can't write them, so nothing from the notes is in here.
pub struct Source {
    files: HashMap<String, String>,
    words: HashSet<String>,
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// `…:12:5`, the end of a stack frame.
fn split_place(place: &str) -> Option<(&str, usize, usize)> {
    let mut parts = place.rsplitn(3, ':');
    let col = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    Some((parts.next()?, line, col))
}

impl Source {
    pub fn read(ui_dir: &Path) -> Self {
        let mut files = HashMap::new();
        for entry in jail::list_files(ui_dir).unwrap_or_default() {
            if entry.path.starts_with("vendor/") || jail::normalize(&entry.path).is_err() {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(ui_dir.join(&entry.path)) {
                files.insert(entry.path, text);
            }
        }
        let mut words = HashSet::new();
        for text in files.values() {
            words.extend(text.split(|c| !word_char(c)).filter(|w| !w.is_empty()).map(str::to_string));
            words.extend(text.split(|c| !word_char(c) && c != '-').filter(|w| w.contains('-')).map(str::to_string));
        }
        Self { files, words }
    }

    /// A name (`status`, `item.meta.due`) whose every part is a word of the interface's code.
    pub fn names(&self, name: &str) -> bool {
        let name = name.replace("(intermediate value)", "").replace("(...)", "").replace("?.", ".");
        let mut parts = name.split('.').filter(|p| !p.is_empty()).peekable();
        parts.peek().is_some() && parts.all(|p| self.words.contains(p))
    }

    /// Whether the code says exactly this.
    fn quotes(&self, text: &str) -> bool {
        !text.trim().is_empty() && self.files.values().any(|f| f.contains(text))
    }

    /// `place` if it is a line and column that one of the files really has.
    fn place<'a>(&self, place: &'a str) -> Option<&'a str> {
        let (path, line, col) = split_place(place)?;
        let text = self.files.get(path)?.lines().nth(line.checked_sub(1)?)?;
        (col >= 1 && col <= text.encode_utf16().count() + 1).then_some(place)
    }

    fn message(&self, text: &str) -> Option<String> {
        let known = FIXED.contains(&text)
            || AROUND_A_NAME.iter().any(|(before, after)| {
                text.strip_prefix(before).and_then(|r| r.strip_suffix(after)).is_some_and(|name| self.names(name))
            })
            || text.strip_prefix("Unexpected token '").and_then(|r| r.strip_suffix('\'')).is_some_and(|token| {
                (token.len() <= 3 && token.chars().all(|c| c.is_ascii_punctuation())) || self.names(token)
            });
        known.then(|| text.to_string())
    }

    /// One report from the page, cut down, and whether anything was left out.
    pub fn error(&self, report: &str) -> (String, bool) {
        let (kind, body) = report
            .strip_prefix('[')
            .and_then(|r| r.split_once("] "))
            .filter(|(kind, _)| REPORTS.contains(kind))
            .unwrap_or(("Error", ""));
        match kind {
            "Error" => (format!("[Error] {HIDDEN}"), true),
            "ResourceError" => self.resource(body),
            "CSPViolation" => self.violation(body),
            _ => self.thrown(kind, body),
        }
    }

    fn resource(&self, body: &str) -> (String, bool) {
        let parsed = body.strip_prefix("failed to load <").and_then(|r| r.split_once("> "));
        let Some((tag, url)) = parsed.filter(|(tag, _)| tag.chars().all(|c| c.is_ascii_alphanumeric())) else {
            return (format!("[ResourceError] {HIDDEN}"), true);
        };
        let shown = self.quotes(url);
        let url = if shown { url } else { "(address hidden)" };
        (format!("[ResourceError] failed to load <{tag}> {url}"), !shown)
    }

    fn violation(&self, body: &str) -> (String, bool) {
        let parsed = body.split_once(" blocked ").filter(|(d, _)| d.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
        let Some((directive, rest)) = parsed else {
            return (format!("[CSPViolation] {HIDDEN}"), true);
        };
        let uri = rest.split_once(" (the app").map_or(rest, |(uri, _)| uri);
        let shown = matches!(uri, "inline" | "eval") || self.quotes(uri);
        let uri = if shown { uri } else { "(address hidden)" };
        (format!("[CSPViolation] {directive} blocked {uri} (the app is offline-only)"), !shown)
    }

    /// An exception, a rejected promise or something the page logged.
    fn thrown(&self, kind: &str, body: &str) -> (String, bool) {
        let mut first = body.lines().next().unwrap_or("").trim();
        if let Some((message, place)) = first.strip_suffix(')').and_then(|f| f.rsplit_once(" (")) {
            if split_place(place).is_some() {
                first = message;
            }
        }
        let mut lead = String::new();
        for words in LEADS.iter().chain(ERROR_TYPES.iter()) {
            let colon = if ERROR_TYPES.contains(words) { ": " } else { "" };
            if let Some(rest) = first.strip_prefix(&format!("{words}{colon}")) {
                lead.push_str(words);
                lead.push_str(colon);
                first = rest;
            }
        }
        let message = self.message(first);
        let mut hidden = message.is_none();
        let mut out = format!("[{kind}] {lead}{}", message.as_deref().unwrap_or(HIDDEN));
        // Where: the first line of the report that names a real place in the interface.
        let place = body.lines().find_map(|line| {
            let line = line.trim();
            let found = line
                .strip_suffix(')')
                .and_then(|l| l.rsplit_once('('))
                .map(|(_, p)| p)
                .or_else(|| line.strip_prefix("at "))?;
            self.place(found)
        });
        if let Some(place) = place {
            out.push_str(&format!(" ({place})"));
        }
        // Alpine says which expression in the HTML failed.
        if let Some((_, rest)) = body.split_once("\nExpression: \"") {
            match rest.rsplit_once('"').filter(|(expression, _)| self.quotes(expression)) {
                Some((expression, _)) => out.push_str(&format!(", in the expression \"{expression}\"")),
                None => hidden = true,
            }
        }
        (out, hidden)
    }

    /// Cut down every report (the same line is given once), and say whether anything was left out.
    pub fn errors(&self, reports: &[String]) -> (Vec<String>, bool) {
        let mut out: Vec<String> = Vec::new();
        let mut hidden = false;
        for report in reports {
            let (line, cut) = self.error(report);
            hidden |= cut;
            if !out.contains(&line) {
                out.push(line);
            }
        }
        (out, hidden)
    }

    /// In a `data_inspect_shape` result, replace the names of kinds and fields that are not words of
    /// the code with numbered stand-ins (the same name gets the same one).
    pub fn hide_names(&self, shape: &mut Value) {
        let mut stand_ins: HashMap<String, String> = HashMap::new();
        if let Some(kinds) = shape.get_mut("kinds") {
            self.rename_keys(kinds, false, &mut stand_ins);
        }
        if let Some(keys) = shape.get_mut("meta_keys") {
            self.rename_keys(keys, false, &mut stand_ins);
        }
        for sample in shape.get_mut("samples").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(kind) = sample["kind"].as_str().map(str::to_string) {
                sample["kind"] = Value::String(self.stand_in(&kind, &mut stand_ins));
            }
            self.rename_keys(&mut sample["meta"], true, &mut stand_ins);
        }
    }

    fn stand_in(&self, name: &str, stand_ins: &mut HashMap<String, String>) -> String {
        if self.words.contains(name) || (name.contains('.') && self.names(name)) {
            return name.to_string();
        }
        let next = format!("(hidden name {})", stand_ins.len() + 1);
        stand_ins.entry(name.to_string()).or_insert(next).clone()
    }

    fn rename_keys(&self, value: &mut Value, deep: bool, stand_ins: &mut HashMap<String, String>) {
        let Value::Object(map) = value else { return };
        let old = std::mem::replace(map, Map::new());
        for (name, mut inner) in old {
            if deep {
                self.rename_keys(&mut inner, true, stand_ins);
            }
            map.insert(self.stand_in(&name, stand_ins), inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SECRET: &str = "Dear diary, the surgery is on Friday";

    fn source() -> (Source, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let js = "function board() {\n  const items = filteredNotes.map((n) => n.title);\n}\n";
        let html = "<div x-for=\"item in visibleItems\" data-kind=\"task\" x-text=\"item.meta.status\"></div>\n";
        std::fs::create_dir_all(dir.path().join("features/board")).unwrap();
        std::fs::create_dir_all(dir.path().join("vendor")).unwrap();
        std::fs::write(dir.path().join("features/board/board.js"), js).unwrap();
        std::fs::write(dir.path().join("index.html"), html).unwrap();
        std::fs::write(dir.path().join("vendor/lib.js"), "var surgery;\n").unwrap();
        (Source::read(dir.path()), dir)
    }

    #[test]
    fn the_engine_s_own_errors_come_through_with_their_place() {
        let (source, _dir) = source();
        let report = "[RuntimeError] Uncaught ReferenceError: filteredNotes is not defined (features/board/board.js:2:17)\n\
                      ReferenceError: filteredNotes is not defined\n    at features/board/board.js:2:17";
        let (line, hidden) = source.error(report);
        assert_eq!(line, "[RuntimeError] Uncaught ReferenceError: filteredNotes is not defined (features/board/board.js:2:17)");
        assert!(!hidden);

        let (line, hidden) = source.error(
            "[UnhandledPromise] TypeError: Cannot read properties of undefined (reading 'title')\n    at board (features/board/board.js:2:5)",
        );
        assert_eq!(line, "[UnhandledPromise] TypeError: Cannot read properties of undefined (reading 'title') (features/board/board.js:2:5)");
        assert!(!hidden);

        let (line, hidden) = source.error("[ConsoleWarn] Alpine Expression Error: visibleItems is not defined\n\nExpression: \"item in visibleItems\"\n\n <div>");
        assert_eq!(line, "[ConsoleWarn] Alpine Expression Error: visibleItems is not defined, in the expression \"item in visibleItems\"");
        assert!(!hidden);

        assert_eq!(source.error("[ResourceError] failed to load <div> index.html").1, true, "not something the code says");
        assert_eq!(source.error("[CSPViolation] style-src-elem blocked inline (the app is offline-only: …)").1, false);
    }

    #[test]
    fn note_text_does_not_come_through() {
        let (source, _dir) = source();
        let reports = [
            format!("[ConsoleError] {SECRET}"),
            format!("[ConsoleError] note: {{\"body\":\"{SECRET}\"}}"),
            format!("[ConsoleWarn] Alpine Expression Error: {SECRET}\n\nExpression: \"{SECRET}\""),
            format!("[RuntimeError] Uncaught SyntaxError: Unexpected token 'D', \"{SECRET}\" is not valid JSON (index.html:1:1)"),
            format!("[RuntimeError] {SECRET} is not defined"),
            // A name that is data, not code (`lookup[note.title]()`).
            "[UnhandledPromise] TypeError: Cannot read properties of undefined (reading 'surgery')".to_string(),
            format!("[RuntimeError] boom ({SECRET}:1:1)\n    at {SECRET}"),
            format!("[ResourceError] failed to load <img> {SECRET}"),
            format!("[CSPViolation] img-src blocked https://x.invalid/{SECRET} (the app is offline-only: …)"),
            format!("[{SECRET}] x"),
            SECRET.to_string(),
        ];
        let (lines, hidden) = source.errors(&reports);
        assert!(hidden);
        let all = lines.join("\n");
        for word in ["diary", "surgery", "Friday", "x.invalid"] {
            assert!(!all.contains(word), "{word} got through:\n{all}");
        }
    }

    #[test]
    fn places_that_the_files_do_not_have_are_left_out() {
        let (source, _dir) = source();
        // A page can make up any line and column, which would be a way to spell things out.
        for place in ["features/board/board.js:900:1", "features/board/board.js:1:9000", "missing.js:1:1", "vendor/lib.js:1:1"] {
            let (line, _) = source.error(&format!("[RuntimeError] boom ({place})"));
            assert_eq!(line, "[RuntimeError] (message hidden)", "{place}");
        }
    }

    #[test]
    fn names_the_code_does_not_use_are_stood_in_for() {
        let (source, _dir) = source();
        let mut shape = json!({
            "kinds": { "task": { "count": 1 }, SECRET: { "count": 2 } },
            "meta_keys": { "status": { "count": 1 }, "meta.status": { "count": 1 }, SECRET: { "count": 1 } },
            "samples": [{ "kind": SECRET, "meta": { "status": "<string>", "surgery": { "Friday": "<number>" } } }],
        });
        source.hide_names(&mut shape);
        let text = shape.to_string();
        for word in ["diary", "surgery", "Friday"] {
            assert!(!text.contains(word), "{word} got through: {text}");
        }
        assert!(shape["kinds"]["task"].is_object() && shape["meta_keys"]["status"].is_object(), "{text}");
        assert!(shape["meta_keys"]["meta.status"].is_object(), "{text}");
        assert_eq!(shape["samples"][0]["kind"], "(hidden name 1)", "the same name, the same stand-in: {text}");
    }
}
