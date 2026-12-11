# AI Usage

## Tools

- Claude Code (Claude Opus), used in the terminal.

## Workflow

1. **Spec interview.** In plan mode I described the system and requirements. Claude asked me about edge cases one at a time (locked accounts, negative balance, client mismatch, duplicates, bad rows, amount type, output format, exit codes). Then I gave my own design idea and Claude reviewed it and asked about details (errors, Tx shape, csv reading). After that I gave my list of test cases and Claude added missing ones. I made the decisions, SPEC.md was written only at the end.
2. **Implementation.** Claude implemented the code and tests from SPEC.md.
3. **My review.** I reviewed the code and gave Claude a list of fixes, which it applied.
4. **Second review.** A review in a separate session, without the earlier context. I accepted some findings and skipped others; the accepted ones were applied.

Each step is a separate commit in the git history.

## Transcripts

Full transcripts of the sessions are sent by email.
