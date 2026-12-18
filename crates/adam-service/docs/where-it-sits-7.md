# Where it sits (7)

`MODEL_URGENCY_DEFERRED_ORDER` (`tier-first`, the default, or `off-peak-first`) becomes `ModelConfig::urgency.deferred_order`: which of the service tier and `MODEL_PEAK_HOURS` a deferred call tries first when both are on (with `off-peak-first` a call inside the peak hours parks instead of making the tier request). Any other word is a startup problem. `adam_model::UrgencyPolicy` gains `deferred_order`: a literal needs it.

`default_si_memory_dir` (`adam_service::default_si_memory_dir`) is where L1 lives when `SI_MEMORY_DIR` is unset: a `memory` folder in `$STATE_DIRECTORY`, else `$XDG_STATE_HOME/adam`, else `.adam` under the agent folder (`.adam` in the working directory with none).
