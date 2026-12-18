# Descriptors

Entering closes every descriptor above standard error except those the host lists (`EngineProfile::keeping_descriptor`). So a descriptor made before the call keeps no power: an inotify descriptor, a descriptor of a file outside the grants.

**`close_range` closes descriptors that Rust objects may still own.** The host lists every descriptor it means to keep, or
forgets (`std::mem::forget`, `into_raw_fd`) the objects that own the others before it enters. A debug build aborts with "IO
Safety violation: owned file descriptor already closed" when one is dropped later. A release build would close whatever
descriptor has since reused that number.
