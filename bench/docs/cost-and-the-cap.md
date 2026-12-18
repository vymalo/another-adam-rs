# Cost and the cap

Part of the [bench guide](../README.md).

**Cost.** A call costs `(input - cached - cache write) * input price + cached * cached price + cache write * write price + output * output price`, rounded up to a micro-dollar. Reasoning is inside the output. A call with no usable `usage` is charged its worst case and flagged. The agents' own counts are shown beside the meter's and never decide anything.

**The cap.** A run reserves its budget before it starts. It starts only if spent plus reserved plus this reservation fits the cap. Exactly at the cap fits; one micro-dollar over does not. Each call's worst case must fit what is left of the run's reservation. That is the input at one token per three bytes plus the clamped output. Else the meter answers `429` with `bench budget reached` and forwards nothing. If actual spend reaches the cap, every call is refused.

**The cap is soft by one call per running slot.** A call that reports more usage than its worst case takes its run, and so the total, past its reservation by that call's excess. Then the next call is refused. Calls in flight at once can each do so. The excess is what the endpoint billed above the estimate, which is why the worst case is generous.
