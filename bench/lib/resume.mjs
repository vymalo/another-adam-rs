/**
 * The resume phase's runs (ANR-1576): the plan, the kill spec and the checks must name the same
 * ids, so they are spelled here once. The phase runs the `opencode-prompt` agent, so a run id is
 * `fix-add-opencode-prompt-max`. The dry run once spelled them `…-opencode-max`, which no plan
 * makes: the kill never fired, the child exited 0, and every check read `state undefined`.
 */
export const RESUME_AGENT = 'opencode-prompt';
export const resumeRun = (task) => `${task}-${RESUME_AGENT}-max`;
// The shapes `checkResume` takes: `finished` and `later` are lists, `killed` is one run.
export const RESUME_RUNS = {
  finished: [resumeRun('hello')],
  killed: resumeRun('fix-add'),
  later: [resumeRun('wrong')],
};
