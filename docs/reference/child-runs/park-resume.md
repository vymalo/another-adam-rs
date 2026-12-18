# A park on the model: resume and limits

- **The resume.** A message or resume to a run waiting on a parked child sends that child one `adam.resume` (`Ctx::resume_child`, which wakes only the caller's children). Its id is derived from the waking message's id and the child's run id. A replayed step writes the same id, and the child drops a copy it has read (`read_ids`). **Only a resume
  goes down, never text.** Each level forwards to its own pending child.
- **401 and 403 are the child's.** The root's task is `working` with the reason while the child is on a timer, never `auth-required`. The gateway refused the child's call, not the root's.
- **The coder's commands.** An until-woken park (own or a child's) ends the coder's background commands as a question
  does. A timer park keeps them, bounded by `MODEL_PARK_LIMIT`.
