//! Turns an agent's rendered terminal screen into readable text: thinking, replies, and a pending question.

use regex::Regex;
use std::sync::LazyLock;

/// One question in a questions block. Empty `options` means the user types an answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Question {
    pub prompt: String,
    pub detail: String,
    pub options: Vec<String>,
    /// An answer the agent suggests. Empty when it has none. For a multi question it lists
    /// the suggested options, separated by `;`.
    pub suggestion: String,
    /// `A: multi`. The user may choose any number of the options, or none.
    pub multi: bool,
    /// `A: optional`. The user may leave the typed answer empty.
    pub optional: bool,
    /// `A: fields`. Each option is a field name with its own box. The user fills the ones they want.
    pub fields: bool,
}

/// Ask is what an agent left for the user: a question, or the result of its work.
/// `questions` is the questions block. `prompt` and `options` are the single question
/// recognized when the agent did not use that block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    pub prompt: String,
    pub options: Vec<String>,
    pub questions: Vec<Question>,
    /// The summary from a result block: the agent finished its work and waits for the user to approve it.
    pub result: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Answer,
    Thinking,
}

struct Spoken {
    kind: LineKind,
    text: String,
}

static OPTION_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[0-9]+[.)]|[-*•]|[❯›])[\t\n\x0C\r ]+(.+)$").unwrap());
static WORKED_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^worked for [0-9]").unwrap());
static CLOCK_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+\d{1,2}:\d{2}\s*(?:AM|PM)\s*$").unwrap());
static VERSION_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^v[0-9]{4}\.").unwrap());
static SHELL_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^@\t\n\x0C\r ]+@[^\t\n\x0C\r ]+").unwrap());
static USER_ASK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(should i|do you|would you|can i|please|which|what should|could you|confirm)(?-u:\b)").unwrap()
});

/// Transcript keeps an agent's thinking and replies, and a question when the agent is waiting.
pub fn transcript(screen: &str) -> (String, Ask) {
    if let Some((questions, range)) = questions_block(screen) {
        let mut cleaned = String::new();
        cleaned.push_str(&screen[..range.start]);
        cleaned.push_str(&screen[range.end..]);
        let (text, _) = transcript_body(&cleaned);
        return (
            text,
            Ask {
                questions,
                ..Ask::default()
            },
        );
    }
    if let Some((result, range)) = result_block(screen) {
        let mut cleaned = String::new();
        cleaned.push_str(&screen[..range.start]);
        cleaned.push_str(&screen[range.end..]);
        let (text, _) = transcript_body(&cleaned);
        return (
            text,
            Ask {
                result,
                ..Ask::default()
            },
        );
    }
    transcript_body(screen)
}

/// The transcript without looking for a questions block.
fn transcript_body(screen: &str) -> (String, Ask) {
    let mut lines = spoken_lines(screen);
    let ask = match question_at_end(&lines) {
        Some((ask, at)) => {
            lines.truncate(at);
            ask
        }
        None => Ask::default(),
    };
    let join = |kind: LineKind| {
        let texts: Vec<&str> = lines
            .iter()
            .filter(|line| line.kind == kind)
            .map(|line| line.text.as_str())
            .collect();
        texts.join("\n")
    };
    let mut out = String::new();
    let thinking = join(LineKind::Thinking);
    if !thinking.is_empty() {
        out.push_str("Thinking\n");
        out.push_str(&thinking);
    }
    let answer = join(LineKind::Answer);
    if !answer.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&answer);
    }
    (out.trim().to_string(), ask)
}

/// The screen's content lines, each marked as thinking or answer. A blank line ends a thinking block.
fn spoken_lines(screen: &str) -> Vec<Spoken> {
    let mut lines: Vec<Spoken> = Vec::new();
    let mut thinking = false;
    for line in screen.split('\n') {
        let line = unframe(line);
        if line.is_empty() {
            thinking = false;
            continue;
        }
        if chrome_line(line) {
            continue;
        }
        if is_thinking_header(line) {
            thinking = true;
            continue;
        }
        let kind = if thinking { LineKind::Thinking } else { LineKind::Answer };
        let text = without_clock(line);
        if text.is_empty() {
            continue;
        }
        lines.push(Spoken {
            kind,
            text: text.to_string(),
        });
        if kind == LineKind::Answer {
            thinking = false;
        }
    }
    lines
}

/// A question that ends the screen: the question line and the choices after it. Returns the question and
/// the index of its line; the lines from there on are not part of the transcript.
fn question_at_end(lines: &[Spoken]) -> Option<(Ask, usize)> {
    let mut options: Vec<String> = Vec::new();
    let mut start = lines.len();
    while start > 0 {
        let Some(option) = option_line(&lines[start - 1].text) else {
            break;
        };
        options.push(option);
        start -= 1;
    }
    options.reverse();
    let at = start.checked_sub(1)?;
    let question = &lines[at].text;
    if !question.ends_with('?') || (options.is_empty() && !user_question(question)) {
        return None;
    }
    Some((
        Ask {
            prompt: question.clone(),
            options,
            ..Ask::default()
        },
        at,
    ))
}

/// A line without the frame some terminals draw around the text, and without the spaces that pad it.
fn unframe(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || ('\u{2500}'..='\u{257f}').contains(&c))
}

/// Terminal decoration that is not part of what the agent said.
fn chrome_line(line: &str) -> bool {
    // The frame around the input box is drawn with these characters.
    let framed = unframe(line);
    if framed.len() != line.len() {
        return chrome_line(framed);
    }
    let lower = line.to_lowercase();
    if lower.contains("pasted text")
        || lower.contains("run everything")
        || lower.contains("npmrc")
        || lower.contains("nvm ")
        || lower.starts_with("tip:")
        || lower == "cursor agent"
        || lower == "auto"
        || lower.starts_with("auto \u{b7}")
        || lower.contains("always-approve")
        || lower.contains("accept suggestion")
        || lower.contains("shift+tab")
        || lower.contains("ctrl+x:")
        || lower.ends_with("[unified]")
        || WORKED_LINE.is_match(line)
        || lower.contains("[dashboard]")
        || lower.contains("user_prompt_submit hook")
        || lower.contains("hook (global/settings) failed")
        || (line.contains("~/") && line.contains('\u{2502}'))
        || line.starts_with("~/")
        || line.starts_with('\u{276f}')
        || line.starts_with('\u{203a}')
        || (line.contains('@') && line.contains("cursor-agent"))
    {
        return true;
    }
    if VERSION_LINE.is_match(line) || SHELL_LINE.is_match(line) {
        return true;
    }
    !line.chars().any(|c| c.is_alphabetic() || c.is_numeric())
}

/// A clock drawn at the right edge of a terminal row, joined onto the text when the screen is read.
fn without_clock(line: &str) -> &str {
    match CLOCK_SUFFIX.find(line) {
        Some(found) => line[..found.start()].trim_end(),
        None => line,
    }
}

fn is_thinking_header(line: &str) -> bool {
    matches!(
        line.trim_matches(&[':', ' '][..]).to_lowercase().as_str(),
        "thinking" | "thought" | "thoughts" | "reasoning"
    )
}

/// The text of a choice line (`1. text`, `- text`, `❯ text`); a line that is itself a question is not a choice.
fn option_line(line: &str) -> Option<String> {
    let caps = OPTION_LINE.captures(line)?;
    let text = caps.get(1)?.as_str().trim();
    if text.is_empty() || text.ends_with('?') {
        return None;
    }
    Some(text.to_string())
}

fn user_question(line: &str) -> bool {
    USER_ASK.is_match(line)
}

const QUESTIONS_START: &str = "===== QUESTIONS =====";
const QUESTIONS_END: &str = "===== END QUESTIONS =====";

const RESULT_START: &str = "===== RESULT =====";
const RESULT_END: &str = "===== END RESULT =====";

/// The body and the range of the last finished block between `open` and `close`, when nothing the agent said
/// comes after it.
fn last_block<'a>(screen: &'a str, open: &str, close: &str) -> Option<(&'a str, std::ops::Range<usize>)> {
    let start = screen.rfind(open)?;
    let body_at = start + open.len();
    let end_rel = screen[body_at..].find(close)?;
    let body_end = body_at + end_rel;
    let end = body_end + close.len();
    let trailing = screen[end..].lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && !chrome_line(line)
    });
    if trailing {
        return None;
    }
    Some((&screen[body_at..body_end], start..end))
}

/// The last finished questions block, when nothing the agent said comes after it.
fn questions_block(screen: &str) -> Option<(Vec<Question>, std::ops::Range<usize>)> {
    let (body, range) = last_block(screen, QUESTIONS_START, QUESTIONS_END)?;
    let questions = parse_questions(body);
    if questions.is_empty() {
        return None;
    }
    Some((questions, range))
}

/// The summary of the last finished result block, when nothing the agent said comes after it.
/// The instruction in the launch prompt has the same two lines; its body is not a result.
fn result_block(screen: &str) -> Option<(String, std::ops::Range<usize>)> {
    let (body, range) = last_block(screen, RESULT_START, RESULT_END)?;
    if body.contains("The block ends with this line") {
        return None;
    }
    let summary: Vec<String> = body
        .lines()
        .map(unframe)
        .filter(|line| !line.is_empty())
        .map(|line| match line.strip_prefix("\u{2022} ") {
            Some(item) => format!("- {item}"),
            None => line.to_string(),
        })
        .collect();
    if summary.is_empty() {
        return None;
    }
    Some((summary.join("\n"), range))
}

/// Questions inside one block. `A: choice` takes the following `-` lines; anything else is typed.
fn parse_questions(body: &str) -> Vec<Question> {
    let mut questions = Vec::new();
    let mut current: Option<Question> = None;
    let mut choosing = false;
    let mut suggesting = false;
    for raw in split_inline_suggestions(body) {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix("Q:") {
            push_question(&mut questions, current.take());
            choosing = false;
            suggesting = false;
            let prompt = name.trim();
            if !prompt.is_empty() {
                current = Some(Question {
                    prompt: prompt.to_string(),
                    ..Question::default()
                });
            }
            continue;
        }
        let Some(question) = current.as_mut() else {
            continue;
        };
        if let Some(kind) = line.strip_prefix("A:") {
            suggesting = false;
            let kind = kind.trim().to_ascii_lowercase();
            question.multi = matches!(kind.as_str(), "multi" | "multiple" | "multi choice" | "multi-choice");
            question.optional = matches!(kind.as_str(), "optional" | "text optional" | "optional text");
            question.fields = matches!(kind.as_str(), "fields" | "field");
            choosing = question.multi || question.fields || matches!(kind.as_str(), "choice" | "choose");
            if !choosing {
                question.options.clear();
            }
            continue;
        }
        if let Some(text) = line.strip_prefix("S:") {
            suggesting = true;
            append_suggestion(question, text.trim());
            continue;
        }
        if choosing {
            if let Some(option) = option_text(line) {
                suggesting = false;
                if !option.is_empty() {
                    question.options.push(option.to_string());
                }
                continue;
            }
            // A long option wraps on the terminal. The next line continues that option.
            if !suggesting {
                if let Some(last) = question.options.last_mut() {
                    last.push(' ');
                    last.push_str(line);
                    continue;
                }
            }
        }
        if suggesting {
            append_suggestion(question, line);
            continue;
        }
        if !question.detail.is_empty() {
            question.detail.push(' ');
        }
        question.detail.push_str(line);
    }
    push_question(&mut questions, current);
    questions
}

/// A terminal that draws markdown joins a `S:` line onto the option above it, as in `- Soft delete S: Soft delete`.
/// Splits such a line back into the option and the `S:` line.
fn split_inline_suggestions(body: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in body.lines() {
        let line = unframe(raw);
        let marked = ["Q:", "A:", "S:"].iter().any(|mark| line.starts_with(mark));
        match line.find(" S: ") {
            Some(at) if !marked && option_text(line).is_some() => {
                lines.push(line[..at].to_string());
                lines.push(line[at + 1..].to_string());
            }
            _ => lines.push(line.to_string()),
        }
    }
    lines
}

/// The text of an option line. The agent writes `- `, and a terminal may draw it as `*` or a dot.
fn option_text(line: &str) -> Option<&str> {
    ["- ", "* ", "\u{2022} ", "\u{b7} "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))
        .map(str::trim)
}

fn append_suggestion(question: &mut Question, text: &str) {
    if text.is_empty() {
        return;
    }
    if !question.suggestion.is_empty() {
        question.suggestion.push(' ');
    }
    question.suggestion.push_str(text);
}

fn push_question(questions: &mut Vec<Question>, current: Option<Question>) {
    if let Some(question) = current {
        if !question.prompt.trim().is_empty() {
            questions.push(question);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_keeps_thinking_and_answer() {
        let screen = [
            "Cursor Agent",
            "v2026.11.13",
            "Tip: Use /plan to plan ahead.",
            "[Pasted text #1 +647 lines]",
            "Thinking",
            "The invoice page needs a handler.",
            "",
            "I added the invoice route and its test.",
            "Auto",
            "~/Documents/app/docs · main",
            "Run Everything",
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert_eq!(ask.prompt, "", "ask = {ask:?}");
        let want = "Thinking\nThe invoice page needs a handler.\n\nI added the invoice route and its test.";
        assert_eq!(text, want, "text = {text:?}");
    }

    #[test]
    fn transcript_question_with_choices() {
        let screen = [
            "Thinking",
            "Two shapes fit this task.",
            "Which one should I write?",
            "1. Short brief",
            "2. Full specification",
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert!(
            ask.prompt == "Which one should I write?" && ask.options.len() == 2 && ask.options[0] == "Short brief",
            "ask = {ask:?}"
        );
        assert_eq!(text, "Thinking\nTwo shapes fit this task.", "text = {text:?}");
    }

    #[test]
    fn a_question_without_choices_needs_a_user_ask_opening() {
        let (text, ask) = transcript("Done.\nDo you want the tests too?");
        assert_eq!(ask.prompt, "Do you want the tests too?");
        assert!(ask.options.is_empty());
        assert_eq!(text, "Done.");
        let (text, ask) = transcript("Is this fine?");
        assert_eq!(ask, Ask::default());
        assert_eq!(text, "Is this fine?");
        let (text, ask) = transcript("1. only\n2. choices");
        assert_eq!(ask, Ask::default());
        assert_eq!(text, "1. only\n2. choices");
    }

    #[test]
    fn transcript_reads_a_questions_block() {
        let screen = [
            "Thinking",
            "Two things are missing.",
            "===== QUESTIONS =====",
            "Q: Ticket",
            "The Jira key.",
            "A: text",
            "S: PROJ-12",
            "",
            "Q: Scope",
            "What should this cover?",
            "A: choice",
            "- Website only",
            "- Website and mobile",
            "S: Website only",
            "===== END QUESTIONS =====",
            "Auto",
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert_eq!(text, "Thinking\nTwo things are missing.", "text = {text:?}");
        assert_eq!(ask.prompt, "");
        assert_eq!(
            ask.questions,
            vec![
                Question {
                    prompt: "Ticket".into(),
                    detail: "The Jira key.".into(),
                    options: Vec::new(),
                    suggestion: "PROJ-12".into(),
                    ..Default::default()
                },
                Question {
                    prompt: "Scope".into(),
                    detail: "What should this cover?".into(),
                    options: vec!["Website only".into(), "Website and mobile".into()],
                    suggestion: "Website only".into(),
                    ..Default::default()
                },
            ]
        );
    }

    #[test]
    fn an_unfinished_questions_block_stays_in_the_transcript() {
        let (text, ask) = transcript("Working.\n===== QUESTIONS =====\nQ: Ticket\nThe Jira key.\nA: text\n");
        assert!(ask.questions.is_empty(), "ask = {ask:?}");
        assert!(text.contains("Q: Ticket"), "text = {text:?}");
    }

    #[test]
    fn the_launch_instruction_is_not_a_question() {
        let screen = "The block begins with this line:\n===== QUESTIONS =====\nThe block ends with this line:\n===== END QUESTIONS =====\n";
        let (text, ask) = transcript(screen);
        assert!(ask.questions.is_empty(), "ask = {ask:?}");
        assert!(text.contains("The block begins"), "text = {text:?}");
    }

    #[test]
    fn a_wrapped_option_and_drawn_bullets_still_parse() {
        let screen = "Need one answer.\n===== QUESTIONS =====\nQ: Inputs\nDo you want to give inputs?\nA: choice\n\u{2022} Yes, I want to give\nsome inputs\n\u{2022} No, continue without inputs\nS: No, continue without inputs\n===== END QUESTIONS =====\n";
        let (_, ask) = transcript(screen);
        assert_eq!(ask.questions.len(), 1, "ask = {ask:?}");
        assert_eq!(
            ask.questions[0].options,
            vec!["Yes, I want to give some inputs", "No, continue without inputs"]
        );
        assert_eq!(ask.questions[0].suggestion, "No, continue without inputs");
        assert_eq!(ask.questions[0].detail, "Do you want to give inputs?");
    }

    #[test]
    fn multi_and_optional_questions_are_marked() {
        let screen = "Need input.\n===== QUESTIONS =====\nQ: Inputs\nWhich do you give?\nA: multi\n- Ticket\n- Scope\nS: Ticket; Scope\n\nQ: Note\nAnything to add?\nA: optional\n\nQ: Details\nWhich do you give?\nA: fields\n- Ticket\n- Branch\n\nQ: Name\nYour name?\nA: text\n===== END QUESTIONS =====\n";
        let (_, ask) = transcript(screen);
        assert_eq!(ask.questions.len(), 4, "ask = {ask:?}");
        let [inputs, note, details, name] = &ask.questions[..] else {
            panic!("{ask:?}")
        };
        assert!(inputs.multi && !inputs.optional);
        assert_eq!(inputs.options, vec!["Ticket", "Scope"]);
        assert_eq!(inputs.suggestion, "Ticket; Scope");
        assert!(note.optional && !note.multi && note.options.is_empty());
        assert!(details.fields && !details.multi && details.options == vec!["Ticket", "Branch"]);
        assert!(!name.optional && !name.multi && !name.fields);
    }

    #[test]
    fn a_block_drawn_by_the_terminal_still_becomes_questions() {
        // The `S:` lines are joined onto the last option, the end line onto the last `S:` line,
        // and the screen ends with the timing and the input box frame.
        let screen = [
            "No file was created.",
            "===== QUESTIONS =====",
            "Q: Area",
            "Which area folder should hold the requirement?",
            "A: choice",
            "\u{2022} admin (Recommended)",
            "\u{2022} user S: admin",
            "Q: UserFields",
            "Which fields does a user record have?",
            "A: multi",
            "\u{2022} Email",
            "\u{2022} Status S: Email",
            "Q: GuideMissing",
            "How should I proceed?",
            "A: choice",
            "\u{2022} Write with defaults (Recommended)",
            "\u{2022} Wait for setup S: Write with defaults ===== END QUESTIONS =====",
            "Worked for 30s",
            "\u{2514}\u{2500}\u{2500}\u{2500}\u{2500} Auto \u{b7} always-approve \u{2518}",
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert_eq!(text, "No file was created.", "text = {text:?}");
        assert_eq!(ask.questions.len(), 3, "ask = {ask:?}");
        assert_eq!(ask.questions[0].options, vec!["admin (Recommended)", "user"]);
        assert_eq!(ask.questions[0].suggestion, "admin");
        assert_eq!(ask.questions[1].options, vec!["Email", "Status"]);
        assert_eq!(ask.questions[1].suggestion, "Email");
        assert_eq!(ask.questions[2].suggestion, "Write with defaults");
        assert_eq!(ask.questions[2].options.len(), 2);
    }

    #[test]
    fn the_input_box_under_a_questions_block_is_not_the_agent_speaking() {
        // Cursor draws the suggested answer in the composer and folds the block on screen.
        // The fences stay in the scroll the user sees, with the composer on the next lines.
        let screen = [
            "The document repository is not ready.",
            "===== QUESTIONS =====",
            "Q: Index",
            "How should I continue?",
            "A: choice",
            "- Read files",
            "- Wait for setup S: Wait for setup ===== END QUESTIONS =====",
            "\u{2502} \u{276f} Wait for setup \u{2502}",
            "\u{2570}\u{2500}\u{2500} Grok 4.7 (high) \u{b7} always-approve \u{2500}\u{256f}",
            "Tab/\u{2192}:accept suggestion  \u{2502}  Shift+Tab:mode  \u{2502}  Ctrl+x:shortcuts [unified]",
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert_eq!(text, "The document repository is not ready.", "text = {text:?}");
        assert_eq!(ask.questions.len(), 1, "ask = {ask:?}");
        assert_eq!(ask.questions[0].prompt, "Index");
        assert_eq!(ask.questions[0].detail, "How should I continue?");
        assert_eq!(ask.questions[0].options, vec!["Read files", "Wait for setup"]);
        assert_eq!(ask.questions[0].suggestion, "Wait for setup");
    }

    #[test]
    fn the_status_bar_under_the_questions_is_not_the_agent_speaking() {
        let screen = [
            "No file was created.",
            "===== QUESTIONS =====",
            "Q: Area",
            "Which area folder should hold the requirement?",
            "A: choice",
            "\u{2022} admin (Recommended)",
            "\u{2022} user S: admin ===== END QUESTIONS =====",
            "Shift+Tab:mode  \u{2502}  Ctrl+x:shortcuts                         [unified]|[]",
        ]
        .join("\n");
        let (_, ask) = transcript(&screen);
        assert_eq!(ask.questions.len(), 1, "ask = {ask:?}");
        assert_eq!(ask.questions[0].options, vec!["admin (Recommended)", "user"]);
    }

    #[test]
    fn a_result_block_marks_the_work_as_finished() {
        let screen = [
            "Thinking",
            "The file is written.",
            "===== RESULT =====",
            "\u{2022} Wrote admin/user_management/requirement.html",
            "\u{2022} Open: none ===== END RESULT =====",
            "Worked for 30s",
            "Shift+Tab:mode  \u{2502}  Ctrl+x:shortcuts          [unified]|[]",
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert_eq!(
            ask.result, "- Wrote admin/user_management/requirement.html\n- Open: none",
            "ask = {ask:?}"
        );
        assert!(ask.questions.is_empty());
        assert_eq!(text, "Thinking\nThe file is written.", "text = {text:?}");
    }

    #[test]
    fn the_result_instruction_and_later_speech_are_not_a_result() {
        let echoed = "The block begins with this line:\n===== RESULT =====\nThe block ends with this line:\n===== END RESULT =====\n";
        assert!(transcript(echoed).1.result.is_empty());
        // The agent kept going after the block, so the block is old.
        let later = "===== RESULT =====\n- Done\n===== END RESULT =====\nOne more thing: I changed my mind.";
        assert!(transcript(later).1.result.is_empty());
    }

    #[test]
    fn a_block_inside_a_drawn_frame_is_read() {
        // Some tools draw every line inside a box: `\u{2502}   text   \u{2502}`.
        let framed = |line: &str| format!("\u{2502}   {line:<60}\u{2502}");
        let screen = [
            "\u{250c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2510}".to_string(),
            framed("The folder is missing."),
            framed("===== QUESTIONS ====="),
            framed("Q: Area"),
            framed("Which area folder should hold the requirement?"),
            framed("A: choice"),
            framed("\u{2022} admin (Recommended)"),
            framed("\u{2022} user S: admin"),
            framed("Q: Name"),
            framed("The feature folder."),
            framed("A: text"),
            framed("S: admin/user ===== END QUESTIONS ====="),
            "\u{2514}\u{2500}\u{2500}\u{2500}\u{2500}\u{2518}".to_string(),
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert_eq!(text, "The folder is missing.", "text = {text:?}");
        assert_eq!(ask.questions.len(), 2, "ask = {ask:?}");
        assert_eq!(ask.questions[0].options, vec!["admin (Recommended)", "user"]);
        assert_eq!(ask.questions[0].suggestion, "admin");
        assert_eq!(ask.questions[1].suggestion, "admin/user");
        // A result inside a frame too.
        let done = [
            framed("===== RESULT ====="),
            framed("\u{2022} Wrote requirement.html ===== END RESULT ====="),
        ]
        .join("\n");
        assert_eq!(transcript(&done).1.result, "- Wrote requirement.html");
    }

    #[test]
    fn a_reply_after_thought_for_drops_the_status_bar_the_hook_and_the_clock() {
        let screen = [
            "main ~/D/docs  48k / 256k \u{2502} [Dashboard]",
            "Index: Wait for setup",
            "\u{25c6} user_prompt_submit hook (global/settings) failed, ignored: exit code 1",
            "\u{25c6} Thought for 6.1s",
            "I am waiting.                                             8:23 PM",
            "Tell me when that setup is done, and I will continue.",
        ]
        .join("\n");
        let (text, ask) = transcript(&screen);
        assert!(ask.prompt.is_empty() && ask.result.is_empty() && ask.questions.is_empty());
        assert!(!text.contains("[Dashboard]"), "text = {text:?}");
        assert!(
            !text.contains("prompt-hook") && !text.contains("user_prompt_submit"),
            "text = {text:?}"
        );
        assert!(!text.contains("8:23"), "text = {text:?}");
        assert!(text.contains("Thought for 6.1s"), "text = {text:?}");
        assert!(text.contains("I am waiting."), "text = {text:?}");
        assert!(text.contains("Tell me when that setup is done"), "text = {text:?}");
    }
}
