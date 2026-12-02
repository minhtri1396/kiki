//! How an agent tells the app its work is finished. The launch prompt states the block, and the
//! transcript parser reads that same block from the agent's reply. The app shows Approve only after it.

/// Tells the agent to end its reply with one result block when the work is done, then wait.
pub(super) fn write(b: &mut String) {
    b.push('\n');
    b.push_str(
        "Result. When you have finished all the work you were asked to do, end your reply with one result block, \
         then wait. The user approves your work after the block. \
         Write a short summary in the block: one line for each file you wrote or changed, each decision you made, \
         and each point still open, starting with \"- \". \
         Write the block only when the work is done. \
         Do not write it while you wait for the user's answers or for a request from another agent, \
         and do not write it in the same reply as a questions block. \
         If the user sends a comment after the block, do the work it asks for and write a new block.\n",
    );
    b.push_str("The block begins with this line:\n===== RESULT =====\n");
    b.push_str("The block ends with this line:\n===== END RESULT =====\n");
}
