# `#[tool]` (3)

// `State<Units>` is checked when the agent is built, not in the middle of a run.
let _agent = LlmAgent::builder("assistant", Arc::new(MockModel::new()), "my-model")
    .state(Arc::new(Units("C")))
    .tools(tools![GetWeather])
    .try_build()
    .expect("every tool has its state");
```

### What the macro accepts
