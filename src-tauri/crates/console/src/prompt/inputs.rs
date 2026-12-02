//! The input check. When the user gives none of the inputs listed in the agent document, the
//! launch prompt tells the agent to ask the user to confirm before it starts.

/// One input from the Input section of the agent document.
#[derive(Debug, Default, PartialEq)]
struct Input {
    name: String,
    detail: String,
    default: String,
}

/// Writes the input check, or nothing when the agent has no inputs.
pub(super) fn write(b: &mut String, body: &str) {
    let Some(inputs) = section_inputs(body) else {
        return;
    };
    b.push('\n');
    b.push_str("Input check. The Input section of the agent document lists what the user can give you");
    if inputs.is_empty() {
        b.push_str(".\n");
    } else {
        b.push_str(":\n");
        for input in &inputs {
            b.push_str("- ");
            b.push_str(&input.name);
            if !input.detail.is_empty() {
                b.push_str(": ");
                b.push_str(&input.detail);
            }
            if !input.default.is_empty() {
                b.push_str(" (default: ");
                b.push_str(&input.default);
                b.push(')');
            }
            b.push('\n');
        }
    }
    b.push_str(
        "Some of these inputs may come from the message of another agent and not from the user. \
         Do not ask the user for those.\n\
         Do this check first. If the user message gives none of the inputs the user can give, \
         or there is no user message, do not guess and do not start the work. \
         This check replaces any request in the Startup behavior to ask the user for those inputs. \
         Send one questions block with one question named Inputs. \
         The question asks which inputs the user wants to give. \
         Write it as A: fields, with one option for each input the user can give. \
         Use the name of the input as the option. Do not write S:. \
         KIKI shows one box for each option, so the user fills in the inputs in this one step. \
         Do not send a second questions block to ask for the values. \
         The user answers with one line for each input they filled in, written as \"Input name: value\". \
         Use each value as that input. \
         When the user answers \"Inputs: none\", continue without inputs and use the default value of an input that has one.\n\
         When the user message gives at least one input, skip this check. \
         Ask only for a fact you need and cannot find.\n",
    );
}

/// The inputs of the `## Input` section. `None` when the section is missing or empty.
fn section_inputs(body: &str) -> Option<Vec<Input>> {
    let mut inside = false;
    let mut fenced = false;
    let mut found = false;
    let mut inputs: Vec<Input> = Vec::new();
    let mut current: Option<Input> = None;
    for raw in body.lines() {
        let line = raw.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        }
        if !fenced && line.starts_with("## ") {
            if inside {
                break;
            }
            inside = line[3..].trim().eq_ignore_ascii_case("input");
            continue;
        }
        if !inside || line.is_empty() {
            continue;
        }
        found = true;
        if let Some(name) = bold_item(line) {
            inputs.extend(current.take());
            current = Some(Input {
                name,
                ..Input::default()
            });
            continue;
        }
        let Some(input) = current.as_mut() else {
            continue;
        };
        if let Some(value) = line.strip_prefix("Default:") {
            let value = value.trim();
            if value != "(none)" {
                input.default = value.to_string();
            }
        } else if input.detail.is_empty() {
            input.detail = first_sentence(line);
        }
    }
    inputs.extend(current);
    found.then_some(inputs)
}

/// The text up to the first full stop, so a long description stays one short line.
fn first_sentence(line: &str) -> String {
    match line.find(". ") {
        Some(at) => line[..=at].trim().to_string(),
        None => line.to_string(),
    }
}

/// The name of a list item whose line is only `- **Name**`.
fn bold_item(line: &str) -> Option<String> {
    let rest = line.strip_prefix("- **")?;
    let name = rest.strip_suffix("**")?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_details_and_defaults() {
        let body = "## Role\nx\n\n## Input\n\n- **Ticket**\n  The Jira key. More text.\n\n- **Status**\n  Starting status.\n  Default: draft\n\n## Output\n\n- **Report**\n";
        let inputs = section_inputs(body).unwrap();
        assert_eq!(
            inputs,
            vec![
                Input {
                    name: "Ticket".into(),
                    detail: "The Jira key.".into(),
                    default: String::new()
                },
                Input {
                    name: "Status".into(),
                    detail: "Starting status.".into(),
                    default: "draft".into()
                },
            ]
        );
    }

    #[test]
    fn no_input_section_writes_nothing() {
        let mut text = String::new();
        write(&mut text, "## Role\nx\n");
        assert!(text.is_empty());
        write(&mut text, "## Input\n\n## Output\ny\n");
        assert!(text.is_empty());
    }

    #[test]
    fn a_prose_section_still_asks() {
        let mut text = String::new();
        write(&mut text, "## Input\n\nThe user gives a ticket.\n");
        assert!(text.contains("lists what the user can give you.\n"), "{text}");
    }

    #[test]
    fn headings_inside_a_code_fence_do_not_end_the_section() {
        let body = "## Input\n\n- **Ticket**\n  The key.\n\n```\n## Output\n```\n";
        assert_eq!(section_inputs(body).unwrap().len(), 1);
    }
}
