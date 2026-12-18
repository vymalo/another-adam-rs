# Turn on the CPU guard of run pods (draft)

For the person who runs the coder with `runPods.enabled: true`. It stops a run pod that burns CPU for nothing, such as a miner a hostile dependency left running. The design is sys#295. The values are a draft until the owner reconciles the ADR.

Every `sampleSecs` the coder looks at each ready run pod. A pod is **suspect** while two things hold. Its CPU is at or above `highFraction` of its limit (its request, with no limit). No tool has used it for `quietSecs`. It is **flagged** after `sustainedSecs` of suspicion with no gap in the samples. A low sample, any tool activity or unreadable metrics restart the window.

The guard catches **detached** work and idle runs. It does not catch a miner hidden in an endless stream of tool calls. The egress proxy is the wall against a mining pool, and [rule R2](turn-on-the-cpu-guard/the-values.md) is the only signal there.

* [Before you turn it on](turn-on-the-cpu-guard/before-you-turn-it-on.md)
* [The values](turn-on-the-cpu-guard/the-values.md)
* [What it logs](turn-on-the-cpu-guard/what-it-logs.md)
