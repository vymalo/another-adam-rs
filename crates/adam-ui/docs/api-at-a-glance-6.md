# API at a glance (6)

the status is the questions as numbered lines and a data part of `application/vnd.vymalo.questions+json`. `Tool::read_answer` reads the answer (`application/vnd.vymalo.questions-answer+json`, as the payload's `questionsAnswer`) with `validate_answers_with`: a broken one is asked again with its code, a good one is the tool result as a short summary (`The person answered your questions (ask-<id>):`, an entry per question with `chose <option id> "<label>"`, `other`, `value`, `note`, `file`, `skipped`), and "Not now" ends the call with one sentence. Words typed instead reach the model as they are. `answer_summary` is that check for a reader that must judge an answer before the run does (the coder's consent); `entries_any`, `entries_of` and `only_choice` read a summary back |
| `Show`, `SHOW`, `MAX_BLOCKS` | `show { blocks, title? }`, at most 16 blocks; refuses a `Choices` block |
| `UiCatalogTool`, `UI_CATALOG` | `ui_catalog {}` |
| `PlanWork`, `PlanCheck`, `PlanAdd`, `PLAN_WORK`, `PLAN_CHECK`, `PLAN_ADD` | the plan tools: see *The plan* |
