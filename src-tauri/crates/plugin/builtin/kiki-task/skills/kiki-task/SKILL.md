---
name: kiki-task
description: Ask the user with a KIKI questions block and report finished work with a result block. Use when a task is running inside KIKI and you need an answer or you have finished the work.
---

# KIKI task

KIKI reads two blocks from your reply.

## Questions

When you need the user to answer before you continue, stop and send one questions block, then wait. Do not guess.

The block begins with `===== QUESTIONS =====` and ends with `===== END QUESTIONS =====`.

Each question starts with `Q:` and a short name. The next line says what you need. Then one `A:` line:

- `A: text` when the user types an answer
- `A: optional` when the typed answer may be empty
- `A: choice` when the user picks one option
- `A: multi` when the user may pick any number of options
- `A: fields` when each option is a name and the user types a value

For `A: choice`, `A: multi`, and `A: fields`, write one option per line starting with `- `. You may add `S:` and a suggested answer. For `A: multi`, `S:` lists options separated by semicolons. Do not write `S:` for `A: fields`.

## Result

When the work is finished, end your reply with one result block, then wait. The user approves the work after the block.

The block begins with `===== RESULT =====` and ends with `===== END RESULT =====`.

Write a short summary: one line starting with `- ` for each file you changed, each decision, and each point still open.

Do not write a result block while you wait for answers, and do not write it in the same reply as a questions block.
