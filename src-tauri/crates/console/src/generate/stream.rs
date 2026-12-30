//! Reading a running CLI: stdout is decoded into events, stderr is shown as plain log lines.

use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use crate::host::CommandRun;
use crate::text::one_line;

use super::events::parse_event;
use super::{GenerateEvent, GenerateSink};

/// The longest line the readers accept; a longer line ends the read.
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// What the CLI has said so far.
#[derive(Default)]
pub(super) struct StreamState {
    thinking: String,
    pub(super) assistant: String,
    pub(super) plain: String,
    pub(super) final_text: String,
    pub(super) failed: bool,
    pub(super) fail_message: String,
    /// The next assistant text starts a new turn, after a tool call.
    fresh_assistant_turn: bool,
}

struct LogPiece {
    text: String,
    channel: &'static str,
}

fn piece(text: &str, channel: &'static str) -> LogPiece {
    LogPiece {
        text: text.to_string(),
        channel,
    }
}

/// Logs the new part of a streamed field. A later message that repeats the
/// text already received is ignored.
fn grow(have: &mut String, next: &str, channel: &'static str) -> Vec<LogPiece> {
    if next.is_empty() || next == have.as_str() {
        return Vec::new();
    }
    let extra: String;
    if !have.is_empty() && next.starts_with(have.as_str()) {
        extra = next[have.len()..].to_string();
        *have = next.to_string();
    } else if !have.is_empty() && have.starts_with(next) {
        return Vec::new();
    } else {
        extra = next.to_string();
        have.push_str(next);
    }
    if extra.is_empty() {
        return Vec::new();
    }
    vec![piece(&extra, channel)]
}

impl StreamState {
    /// Reads one stdout line and returns the log pieces to show.
    fn consume(&mut self, line: &str) -> Vec<LogPiece> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let event = match parse_event(trimmed) {
            Some(event) if !event.kind.is_empty() => event,
            _ => {
                self.plain.push_str(line);
                self.plain.push('\n');
                return vec![piece(&format!("{line}\n"), "text")];
            }
        };
        match event.kind.as_str() {
            "thinking" => {
                if event.subtype == "completed" {
                    return vec![piece("\n", "think")];
                }
                let body = if event.text.is_empty() {
                    &event.thinking
                } else {
                    &event.text
                };
                grow(&mut self.thinking, body, "think")
            }
            "stream_event" | "content_block_delta" => {
                let delta = if event.kind == "content_block_delta" {
                    &event.delta
                } else {
                    &event.event_delta
                };
                self.delta_pieces(&delta.kind, &delta.text, &delta.thinking)
            }
            "assistant" => self.assistant_pieces(&event.content),
            "tool_call" | "tool_use" => {
                self.fresh_assistant_turn = true;
                Vec::new()
            }
            "item.completed" => {
                if event.item_kind == "thinking" || event.item_kind == "reasoning" {
                    grow(&mut self.thinking, &event.item_text, "think")
                } else {
                    self.take_assistant(&event.item_text)
                }
            }
            "result" => {
                self.final_text = event.result.clone();
                if event.is_error || event.subtype == "error" {
                    self.failed = true;
                    self.fail_message = one_line(&event.result);
                }
                Vec::new()
            }
            "system" | "connection" | "retry" => {
                let line = match (event.kind.as_str(), event.subtype.as_str()) {
                    ("system", "init") => "Started.\n",
                    ("connection", "reconnecting") => "Reconnecting…\n",
                    ("connection", "reconnected") => "Reconnected.\n",
                    ("retry", _) => "Retrying…\n",
                    _ => "",
                };
                if line.is_empty() {
                    Vec::new()
                } else {
                    grow(&mut self.thinking, line, "think")
                }
            }
            _ => Vec::new(),
        }
    }

    /// A whole assistant message: its thinking blocks and its answer blocks.
    fn assistant_pieces(&mut self, content: &[super::events::Block]) -> Vec<LogPiece> {
        let mut thought = String::new();
        let mut answer = String::new();
        for block in content {
            match block.kind.as_str() {
                "thinking" | "reasoning" => {
                    if !block.thinking.is_empty() {
                        thought.push_str(&block.thinking);
                    } else {
                        thought.push_str(&block.text);
                    }
                }
                "text" | "" => answer.push_str(&block.text),
                _ => {}
            }
        }
        let mut pieces = grow(&mut self.thinking, &thought, "think");
        pieces.extend(self.take_assistant(&answer));
        pieces
    }

    /// Keeps the current assistant turn. A tool call, or a new message that
    /// does not continue the text so far, starts the turn over so a preamble
    /// is not glued onto the rewrite.
    fn take_assistant(&mut self, next: &str) -> Vec<LogPiece> {
        if next.is_empty() {
            return Vec::new();
        }
        if self.fresh_assistant_turn {
            self.assistant.clear();
            self.fresh_assistant_turn = false;
        } else if starts_new_turn(&self.assistant, next) {
            self.assistant.clear();
        }
        grow(&mut self.assistant, next, "text")
    }

    fn delta_pieces(&mut self, kind: &str, text: &str, thinking: &str) -> Vec<LogPiece> {
        let mut pieces = Vec::new();
        if !thinking.is_empty() {
            pieces.extend(grow(&mut self.thinking, thinking, "think"));
        } else if kind == "thinking_delta" || kind == "reasoning_delta" {
            pieces.extend(grow(&mut self.thinking, text, "think"));
        }
        if !text.is_empty() && thinking.is_empty() && kind != "thinking_delta" && kind != "reasoning_delta" {
            pieces.extend(self.take_assistant(text));
        }
        pieces
    }

    /// Status and thinking text, as one line, for an error when the model never answered.
    pub(super) fn status_note(&self) -> String {
        one_line(&self.thinking)
    }

    /// The text the model produced: the final result, else the streamed answer, else any plain output.
    pub(super) fn best_text(&self) -> &str {
        [&self.final_text, &self.assistant, &self.plain]
            .into_iter()
            .map(String::as_str)
            .find(|text| !text.is_empty())
            .unwrap_or("")
    }
}

/// True when `next` is a new assistant message, not a continuation of `have`.
/// Streamed pieces of one message usually continue the text or start with a space.
fn starts_new_turn(have: &str, next: &str) -> bool {
    if have.is_empty() || next.is_empty() || next == have {
        return false;
    }
    if next.starts_with(have) || have.starts_with(next) {
        return false;
    }
    !next.starts_with(char::is_whitespace)
}

/// The review object. A CLI result is sometimes a status line, while the JSON was streamed as the answer.
pub(super) fn json_answer(state: &StreamState) -> String {
    for text in [&state.assistant, &state.final_text, &state.plain] {
        if text.contains("\"agents\"") {
            return (*text).clone();
        }
    }
    state.best_text().to_string()
}

/// Reads one line: the trailing `\n` (and a `\r` before it) are dropped. `None` ends the scan,
/// on end of input, a read error, or a line over 1 MiB.
fn scan_line(reader: &mut BufReader<Box<dyn Read + Send>>) -> Option<String> {
    let mut buf = Vec::new();
    match reader.read_until(b'\n', &mut buf) {
        Ok(0) | Err(_) => return None,
        Ok(_) => {}
    }
    if buf.len() > MAX_LINE_BYTES {
        return None;
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn log_event(channel: &str, text: String) -> GenerateEvent {
    GenerateEvent {
        r#type: "log".into(),
        channel: channel.into(),
        text,
        ..Default::default()
    }
}

fn read_generate_lines(
    r: Option<Box<dyn Read + Send>>,
    state: &mut StreamState,
    stop: &AtomicBool,
    emit: &dyn Fn(GenerateEvent),
) {
    let Some(r) = r else { return };
    let mut reader = BufReader::new(r);
    while let Some(line) = scan_line(&mut reader) {
        for p in state.consume(&line) {
            if p.text.is_empty() {
                continue;
            }
            if stop.load(Ordering::SeqCst) {
                return;
            }
            emit(log_event(p.channel, p.text));
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
    }
}

fn read_plain_log(r: Option<Box<dyn Read + Send>>, stop: &AtomicBool, emit: &dyn Fn(GenerateEvent)) {
    let Some(r) = r else { return };
    let mut reader = BufReader::new(r);
    while let Some(line) = scan_line(&mut reader) {
        if line.trim().is_empty() {
            continue;
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
        emit(log_event("text", format!("{line}\n")));
    }
}

/// What reading a CLI to the end found.
pub(super) struct Outcome {
    pub(super) state: StreamState,
    /// How the process ended, when it ended badly.
    pub(super) wait_err: Option<anyhow::Error>,
    /// What the CLI wrote to stderr. Shown when it exited without an answer.
    pub(super) stderr: String,
}

/// Reads both streams until they close, hands every log event to `sink` one at a time, then waits for the process.
///
/// A reader whose event the sink refused stops reading.
pub(super) fn read_output(run: CommandRun, sink: &mut dyn GenerateSink) -> Outcome {
    let CommandRun { stdout, stderr, wait } = run;
    let (tx, rx) = mpsc::channel::<(usize, GenerateEvent)>();
    let stop = [AtomicBool::new(false), AtomicBool::new(false)];
    let stop_ref = &stop;
    let tx_out = tx.clone();
    let tx_err = tx;
    let (state, stderr_text) = std::thread::scope(|s| {
        let out_handle = s.spawn(move || {
            let mut state = StreamState::default();
            read_generate_lines(stdout, &mut state, &stop_ref[0], &|ev| {
                let _ = tx_out.send((0, ev));
            });
            state
        });
        let err_handle = s.spawn(move || {
            let logged = std::sync::Mutex::new(String::new());
            read_plain_log(stderr, &stop_ref[1], &|ev| {
                logged.lock().unwrap_or_else(|err| err.into_inner()).push_str(&ev.text);
                let _ = tx_err.send((1, ev));
            });
            logged.into_inner().unwrap_or_else(|err| err.into_inner())
        });
        for (id, ev) in rx {
            if stop[id].load(Ordering::SeqCst) {
                continue;
            }
            if sink.log(ev).is_err() {
                stop[id].store(true, Ordering::SeqCst);
            }
        }
        (
            out_handle.join().unwrap_or_default(),
            err_handle.join().unwrap_or_default(),
        )
    });
    Outcome {
        state,
        wait_err: wait().err(),
        stderr: stderr_text,
    }
}

const RESULT_START: &str = "===== RESULT =====";
const RESULT_END: &str = "===== END RESULT =====";

/// The text to write into a field. A result block is a status summary, so it is left out.
/// When the CLI result is only that block, the streamed answer is used instead.
/// When the CLI result glues an earlier turn onto the rewrite, the last assistant turn is used.
pub(super) fn answer_text(state: &StreamState, json_answer_wanted: bool) -> String {
    if json_answer_wanted {
        let json = clean_generated(&json_answer(state));
        if !json.is_empty() {
            return json;
        }
    }
    let assistant = clean_generated(&state.assistant);
    let finished = clean_generated(&state.final_text);
    if !assistant.is_empty()
        && (finished.is_empty()
            || finished == assistant
            || finished.ends_with(&assistant)
            || assistant.ends_with(&finished)
            || assistant.starts_with(&finished))
    {
        return assistant;
    }
    if !finished.is_empty() {
        return finished;
    }
    if !assistant.is_empty() {
        return assistant;
    }
    clean_generated(&state.plain)
}

/// Drops every finished result block. An opening marker with no end drops the rest of the text.
fn strip_result_blocks(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(RESULT_START) {
        let prefix = rest[..start].trim_end();
        let after = &rest[start + RESULT_START.len()..];
        let Some(end) = after.find(RESULT_END) else {
            out.push_str(prefix);
            return out;
        };
        rest = after[end + RESULT_END.len()..].trim_start();
        out.push_str(prefix);
        if !prefix.is_empty() && !rest.is_empty() {
            out.push_str("\n\n");
        }
    }
    out.push_str(rest);
    out
}

/// Strips one surrounding Markdown code fence from the model's answer.
fn strip_fence(text: &str) -> String {
    let text = text.trim();
    let Some(rest) = text.strip_prefix("```") else {
        return text.to_string();
    };
    let Some(newline) = rest.find('\n') else {
        return text.to_string();
    };
    let body = rest[newline + 1..].trim();
    let Some(body) = body.strip_suffix("```") else {
        return text.to_string();
    };
    let body = body.trim();
    if body.is_empty() {
        return text.to_string();
    }
    body.to_string()
}

/// The rewritten text, without a surrounding code fence or a result block.
pub(super) fn clean_generated(text: &str) -> String {
    let text = strip_result_blocks(text.trim());
    let text = strip_fence(text.trim());
    strip_result_blocks(text.trim()).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logged(state: &mut StreamState, line: &str) -> Vec<String> {
        state
            .consume(line)
            .into_iter()
            .map(|p| format!("{}:{}", p.channel, p.text))
            .collect()
    }

    #[test]
    fn plain_lines_become_text_and_the_fallback_answer() {
        let mut state = StreamState::default();
        assert_eq!(logged(&mut state, "hello"), ["text:hello\n"]);
        assert!(logged(&mut state, "   ").is_empty());
        assert_eq!(state.best_text(), "hello\n");
    }

    #[test]
    fn best_text_prefers_result_then_assistant_then_plain() {
        let mut state = StreamState {
            plain: "p".into(),
            ..Default::default()
        };
        assert_eq!(state.best_text(), "p");
        state.assistant = "a".into();
        assert_eq!(state.best_text(), "a");
        state.final_text = "f".into();
        assert_eq!(state.best_text(), "f");
    }

    #[test]
    fn a_repeated_message_is_logged_once() {
        let mut state = StreamState::default();
        let line = |text: &str| {
            format!(r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"{text}"}}]}}}}"#)
        };
        assert_eq!(logged(&mut state, &line("Clear")), ["text:Clear"]);
        assert_eq!(logged(&mut state, &line("Clearer")), ["text:er"]);
        assert!(logged(&mut state, &line("Clearer")).is_empty());
        assert!(logged(&mut state, &line("Clear")).is_empty());
    }

    #[test]
    fn connection_events_are_shown_while_the_model_has_not_answered() {
        let mut state = StreamState::default();
        assert_eq!(
            logged(&mut state, r#"{"type":"system","subtype":"init"}"#),
            ["think:Started.\n"]
        );
        assert_eq!(
            logged(&mut state, r#"{"type":"connection","subtype":"reconnecting"}"#),
            ["think:Reconnecting…\n"]
        );
        assert_eq!(state.status_note(), "Started. Reconnecting…");
        assert!(state.best_text().is_empty());
    }

    #[test]
    fn an_error_result_fails_the_run() {
        let mut state = StreamState::default();
        state.consume(r#"{"type":"result","subtype":"error","result":"rate\nlimited"}"#);
        assert!(state.failed);
        assert_eq!(state.fail_message, "rate limited");
    }

    #[test]
    fn code_fences_are_stripped_once() {
        assert_eq!(clean_generated("  ```text\nHello\n```  "), "Hello");
        assert_eq!(clean_generated("```\n```"), "```\n```");
        assert_eq!(clean_generated("no fence"), "no fence");
    }

    #[test]
    fn a_preamble_before_a_tool_call_is_left_out_of_the_answer() {
        let mut state = StreamState::default();
        state.consume(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"I'll"}]}}"#);
        state.consume(r#"{"type":"assistant","message":{"content":[{"type":"text","text":" read the skill."}]}}"#);
        state.consume(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"I'll read the skill."}]}}"#);
        state.consume(r#"{"type":"tool_call","subtype":"started"}"#);
        state.consume(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Manage"}]}}"#);
        state.consume(r#"{"type":"assistant","message":{"content":[{"type":"text","text":" the product list"}]}}"#);
        state.consume(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Manage the product list\n\n===== RESULT =====\n- Rewrote the name\n===== END RESULT ====="}]}}"#,
        );
        state.consume(
            r#"{"type":"result","subtype":"success","result":"I'll read the skill.Manage the product list\n\n===== RESULT =====\n- Rewrote the name\n===== END RESULT ====="}"#,
        );
        assert_eq!(
            state.assistant,
            "Manage the product list\n\n===== RESULT =====\n- Rewrote the name\n===== END RESULT ====="
        );
        assert_eq!(answer_text(&state, false), "Manage the product list");
    }

    #[test]
    fn a_later_assistant_message_replaces_an_earlier_one() {
        let mut state = StreamState::default();
        state.consume(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"I'll read the skill."}]}}"#);
        state.consume(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Manage the product list"}]}}"#,
        );
        state
            .consume(r#"{"type":"result","subtype":"success","result":"I'll read the skill.Manage the product list"}"#);
        assert_eq!(answer_text(&state, false), "Manage the product list");
    }

    #[test]
    fn a_result_block_is_left_out_of_the_answer() {
        let wrapped = "Keep this.\n\n===== RESULT =====\n- Rewrote the field\n===== END RESULT =====";
        assert_eq!(clean_generated(wrapped), "Keep this.");
        let fenced = "```markdown\nKeep this.\n\n===== RESULT =====\n- note\n===== END RESULT =====\n```";
        assert_eq!(clean_generated(fenced), "Keep this.");
        let only = "===== RESULT =====\n- only the summary\n===== END RESULT =====";
        assert_eq!(clean_generated(only), "");
        let open = "Keep this.\n===== RESULT =====\n- unfinished";
        assert_eq!(clean_generated(open), "Keep this.");
        let around = "Before.\n\n===== RESULT =====\n- summary\n===== END RESULT =====\n\nAfter.";
        assert_eq!(clean_generated(around), "Before.\n\nAfter.");
    }

    #[test]
    fn scan_line_drops_line_endings_and_huge_lines() {
        let source = |bytes: Vec<u8>| BufReader::new(Box::new(std::io::Cursor::new(bytes)) as Box<dyn Read + Send>);
        let mut reader = source(b"a\r\nb\n".to_vec());
        assert_eq!(scan_line(&mut reader).as_deref(), Some("a"));
        assert_eq!(scan_line(&mut reader).as_deref(), Some("b"));
        assert_eq!(scan_line(&mut reader), None);
        assert_eq!(scan_line(&mut source(vec![b'x'; MAX_LINE_BYTES + 1])), None);
    }
}
