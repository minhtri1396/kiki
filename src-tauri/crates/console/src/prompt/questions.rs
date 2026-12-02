//! How an agent sends questions back to the user. The launch prompt states the block, and the
//! transcript parser reads that same block from the agent's reply.

/// Tells the agent to ask the user with one questions block, then wait.
pub(super) fn write(b: &mut String) {
    b.push('\n');
    b.push_str(
        "Questions for the user. When you need the user to answer before you continue, \
         stop and send one questions block, then wait. Do not guess.\n\n",
    );
    b.push_str(
        "Each question starts with Q: and a short name. The next line says what you need. \
         Then write one A: line: A: text when the user types an answer, \
         A: optional when the user may leave the typed answer empty, \
         A: choice when the user picks one option, or A: multi when the user may pick any number of options, or none, \
         or A: fields when each option is the name of a value and the user types the ones they want. \
         For A: choice, A: multi, and A: fields, write one option per line starting with \"- \". \
         Keep each option short, on one line, and do not use a semicolon in it. \
         After that you may add S: and a suggested answer. \
         For A: text and A: optional, S: is text the user can accept or edit. \
         For A: choice, S: is one of the options. For A: fields, do not write S:. For A: multi, S: lists options separated by semicolons. \
         One block can hold more than one question. \
         The user answers with the line \"Answers to your questions block:\" and then one line for each question, written as \"Name: value\". \
         For A: multi the value lists the chosen options separated by semicolons. \
         For A: fields the user answers one line for each box they filled in, written as \"Option: value\". \
         The value is none when the user left an optional answer empty, chose no option, or filled in no box.\n\n",
    );
    b.push_str(
        "Q: Ticket\nThe Jira key.\nA: text\nS: PROJ-12\n\nQ: Scope\nWhat should this cover?\nA: choice\n- Website only\n- Website and mobile\nS: Website only\n\nQ: Platforms\nWhich platforms are in scope?\nA: multi\n- Website\n- Mobile\nS: Website\n\nQ: Note\nAnything to add?\nA: optional\n\nQ: Details\nWhich of these do you want to give?\nA: fields\n- Ticket\n- Branch\n\n",
    );
    b.push_str("The block begins with this line:\n===== QUESTIONS =====\n");
    b.push_str("The block ends with this line:\n===== END QUESTIONS =====\n");
}
