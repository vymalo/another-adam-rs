# The wait and who may be asked

![The parent's wait: message is a hint, the timer is the guarantee](wait.svg)

**The message is a hint, the timer is the guarantee.** The runtime sends it after the child's commit, in the worker that
made it. It cannot be part of that commit (the store commits one run at a time). So a crash or store error in between loses
it, and so does a commit whose acknowledgement is lost. The parent therefore keeps a timer for every wait on a child, except one parked on the model until woken ([park](park-on-the-model.md)). `LlmAgentBuilder::wait_poll` (60 s by default) bounds the delay. Each wake without the message is one `load_run`. A failed send is logged at `warn`. A parent that is
finished or gone is logged at `debug`, not an error.

The exception is safe because such a child cannot finish on its own. It can still be **cancelled or woken from outside its
parent's step** (a cancel by id, a delivery to the child). And then the notice is the only path to the parent. One lost
leaves the root `input-required` with a stale reason until a message or resume wakes it, re-reads the child and settles it.

**`Conversation::pending_wait`** is what the parent is parked on. It is a `Question` for the user (once `pending_question`; state stored under that name still loads) or a `Run` for a child. A2A reads a run parked on a timer as `working`, and only a run
parked with no timer as `input-required`. A parent waiting for a child is `working`. If the child waits until woken, the parent waits with no timer and reads `input-required` with the child's reason.
