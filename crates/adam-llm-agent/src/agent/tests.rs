use super::*;

mod thinking_cut_tests {
    use super::*;
    use adam_model::MockModel;

    #[test]
    fn a_message_that_reaches_the_run_starts_the_count_again() {
        let model: DynModel = Arc::new(MockModel::new());
        let agent = LlmAgent::builder("t", model, "m").build();
        let mut state = Conversation::new("work");
        state.thinking_cuts = 2;
        let message = crate::user_message("and also this");
        agent.absorb_inbox(&mut state, vec![message], &HashMap::new());
        assert_eq!(state.thinking_cuts, 0);
    }

    #[test]
    fn an_unreadable_message_does_not() {
        let model: DynModel = Arc::new(MockModel::new());
        let agent = LlmAgent::builder("t", model, "m").build();
        let mut state = Conversation::new("work");
        state.thinking_cuts = 2;
        let junk = Inbound::new("message", json!({ "nothing": true }));
        agent.absorb_inbox(&mut state, vec![junk], &HashMap::new());
        assert_eq!(state.thinking_cuts, 2);
    }

    #[test]
    fn a_cut_turn_with_a_reasoning_block_or_a_carrier_stays() {
        let mut block = Message::Assistant {
            extra_content: None,
            content: vec![],
            tool_calls: vec![],
            reasoning: None,
            provider: Some(adam_model::ProviderTurn::new("m", "e")),
        };
        let Message::Assistant {
            provider: Some(turn),
            ..
        } = &mut block
        else {
            unreachable!("a carrier")
        };
        turn.reasoning = Some(json!({"blocks": []}));
        assert!(
            !LlmAgent::cut_turn_has_nothing_to_send(&block),
            "a block-only turn must not be popped before it is echoed"
        );

        let Message::Assistant {
            provider: Some(turn),
            ..
        } = &mut block
        else {
            unreachable!("a carrier")
        };
        turn.reasoning = None;
        turn.members
            .insert("extra_content".into(), json!({"sig": 1}));
        assert!(!LlmAgent::cut_turn_has_nothing_to_send(&block));

        let empty = Message::Assistant {
            extra_content: None,
            content: vec![],
            tool_calls: vec![],
            reasoning: None,
            provider: None,
        };
        assert!(LlmAgent::cut_turn_has_nothing_to_send(&empty));
        let echoed = Message::Assistant {
            extra_content: None,
            content: vec![],
            tool_calls: vec![],
            reasoning: Some("r".into()),
            provider: None,
        };
        assert!(!LlmAgent::cut_turn_has_nothing_to_send(&echoed));
    }
}

mod render_tests {
    use super::*;

    #[test]
    fn a_child_answers_with_its_text() {
        assert_eq!(
            render_output(Some(&json!({"text": "approved", "artifacts": []}))),
            "approved"
        );
        assert_eq!(render_output(Some(&json!("plain"))), "plain");
        // Anything else is the model's to read as it is: its JSON.
        let other = json!({"verdict": "ok", "n": 2});
        let rendered = render_output(Some(&other));
        assert_eq!(serde_json::from_str::<Value>(&rendered).unwrap(), other);
        assert_eq!(render_output(Some(&json!([1, 2]))), "[1,2]");
        // A `text` that is not a string is not a text.
        assert_eq!(render_output(Some(&json!({"text": 3}))), r#"{"text":3}"#);
    }

    #[test]
    fn no_output_is_said_not_left_empty() {
        for none in [
            None,
            Some(&Value::Null),
            Some(&json!("")),
            Some(&json!({"text": "  "})),
        ] {
            assert_eq!(render_output(none), "(the run finished without output)");
        }
    }
}

mod failure_tests {
    use super::*;

    #[derive(Debug, thiserror::Error)]
    #[error("connection reset")]
    struct Reset;

    #[test]
    fn a_journaled_failure_keeps_the_class_the_hint_and_the_whole_chain() {
        let limited = ModelFailure::from(ModelError::RateLimited {
            retry_after: Some(Duration::from_secs(30)),
        });
        assert!(limited.retryable);
        assert_eq!(limited.retry_after_ms, Some(30_000));
        assert_eq!(limited.class.as_deref(), Some("RateLimited"));

        // The journal is a boundary: the cause is flattened into the message, once. A connection
        // that could not be made is what the OpenAI client reports as `Unreachable` (ADR 0067).
        let transient = ModelFailure::from(ModelError::unreachable().with_source(Reset));
        assert!(transient.retryable);
        assert_eq!(transient.retry_after_ms, None);
        assert_eq!(transient.class.as_deref(), Some("Transient"));
        assert_eq!(
            transient.message,
            "the model endpoint could not be reached: connection reset"
        );

        let auth = ModelFailure::from(ModelError::Auth("bad key".into()));
        assert!(!auth.retryable);
        assert_eq!(auth.class.as_deref(), Some("Unauthenticated"));
    }

    #[tokio::test]
    async fn a_loaded_entry_from_a_source_that_does_not_track_is_not_removed_next_to_groups() {
        struct Tracks;
        #[async_trait]
        impl ToolSource for Tracks {
            async fn specs(&self, _ctx: &SourceCtx) -> Vec<ToolSpec> {
                Vec::new()
            }
            async fn loaded_tools(&self, _ctx: &SourceCtx) -> Option<Vec<String>> {
                Some(vec!["tracked".into()])
            }
            async fn call(
                &self,
                _ctx: &ToolCtx,
                _name: &str,
                _args: Value,
            ) -> Option<Result<ToolOutput, ToolError>> {
                None
            }
        }
        struct Untracked;
        #[async_trait]
        impl ToolSource for Untracked {
            async fn specs(&self, _ctx: &SourceCtx) -> Vec<ToolSpec> {
                Vec::new()
            }
            async fn call(
                &self,
                _ctx: &ToolCtx,
                _name: &str,
                _args: Value,
            ) -> Option<Result<ToolOutput, ToolError>> {
                None
            }
        }
        let ctx = SourceCtx::detached(Map::new()).with_loaded(vec![Loaded {
            loader: "custom".into(),
            tools: vec!["custom__x".into()],
            note: String::new(),
            note_is_server: false,
        }]);
        let sources: Vec<DynToolSource> = vec![Arc::new(Tracks), Arc::new(Untracked)];
        let (tracked, every) = crate::source::loaded_offered(&sources, &ctx).await;
        assert!(
            !every,
            "one source that does not track makes the set unknown: the loop falls back"
        );
        assert_eq!(
            tracked,
            ["tracked"],
            "what a tracking source holds is kept beside the fallback"
        );
        let (none, every) = crate::source::loaded_offered(&[], &ctx).await;
        assert!(
            none.is_empty() && !every,
            "no source tracks nothing: the loop falls back"
        );
    }

    #[tokio::test]
    async fn a_loaded_tool_a_tracking_source_holds_is_not_removed_when_the_request_lacks_it() {
        struct Holds;
        #[async_trait]
        impl ToolSource for Holds {
            async fn specs(&self, _ctx: &SourceCtx) -> Vec<ToolSpec> {
                // The system behind it could not be listed this turn: the loaded tool is absent.
                Vec::new()
            }
            async fn loaded_tools(&self, _ctx: &SourceCtx) -> Option<Vec<String>> {
                Some(vec!["web__search".into()])
            }
            async fn call(
                &self,
                _ctx: &ToolCtx,
                _name: &str,
                _args: Value,
            ) -> Option<Result<ToolOutput, ToolError>> {
                None
            }
        }
        struct Untracked;
        #[async_trait]
        impl ToolSource for Untracked {
            async fn specs(&self, _ctx: &SourceCtx) -> Vec<ToolSpec> {
                Vec::new()
            }
            async fn call(
                &self,
                _ctx: &ToolCtx,
                _name: &str,
                _args: Value,
            ) -> Option<Result<ToolOutput, ToolError>> {
                None
            }
        }
        let ctx = SourceCtx::detached(Map::new()).with_loaded(vec![Loaded {
            loader: "load__group__mine".into(),
            tools: vec!["web__search".into()],
            note: String::new(),
            note_is_server: false,
        }]);
        let sources: Vec<DynToolSource> = vec![Arc::new(Holds), Arc::new(Untracked)];
        let mut request = ModelRequest::new("m");
        let (_, offered, _, _, _) =
            offered_by(&sources, &ctx, &SessionNarrowing::default(), &mut request).await;
        assert_eq!(
            offered,
            ["web__search"],
            "a tool its source still holds is not journaled removed"
        );
        let mut state = Conversation {
            loaded: ctx.loaded().to_vec(),
            ..Default::default()
        };
        state.note_removed(&offered);
        assert!(state.removed_tools.is_empty());
    }

    #[test]
    fn a_run_resumed_at_a_later_turn_seeds_its_loaded_set() {
        let mut state: Conversation =
            serde_json::from_value(json!({"turns": 4, "loaded_servers": ["docs"]})).unwrap();
        assert!(state.seed_loaded());
        assert_eq!(state.loaded[0].loader, "load__group__docs");
        assert!(state.loaded[0].tools.is_empty());
    }

    #[test]
    fn the_loaders_are_recomputed_on_a_runs_first_turn() {
        let stale = Loader {
            name: "load__group__gone".into(),
            holds: Vec::new(),
            note: String::new(),
            note_is_server: false,
        };
        assert!(
            loaders_needed(0, std::slice::from_ref(&stale)),
            "a run's first turn recomputes, even over a carried list"
        );
        assert!(loaders_needed(4, &[]), "an old journal has none to keep");
        assert!(
            !loaders_needed(4, std::slice::from_ref(&stale)),
            "a run in flight keeps what its first turn recorded"
        );
    }

    /// A model call recorded before words could be streamed is a bare response: it reads as a call
    /// whose words were not streamed; one recorded now carries the stream, and says nothing of it when
    /// there is none.
    #[test]
    fn a_recorded_model_call_reads_a_journal_from_before_streaming() {
        let bare = serde_json::to_value(ModelResponse::text("hi")).unwrap();
        let old: Recorded = serde_json::from_value(bare.clone()).unwrap();
        assert_eq!(old.response, ModelResponse::text("hi"));
        assert_eq!(old.stream, None);

        let streamed = Recorded {
            response: ModelResponse::text("hi"),
            stream: Some("run-m0-a1b2c3d4".into()),
            notes: Vec::new(),
            seen: None,
            call: None,
            own_order: Vec::new(),
            reports: Vec::new(),
            sessions_open: None,
            offered: Vec::new(),
            carried: Vec::new(),
            loaders: None,
            task_loaded: Vec::new(),
            grew: false,
            fixed: None,
            added: Vec::new(),
            fixed_system: None,
            words: None,
            action: None,
            request: None,
        };
        let json = serde_json::to_value(&streamed).unwrap();
        assert_eq!(json["stream"], "run-m0-a1b2c3d4");
        assert_eq!(
            json["message"], bare["message"],
            "the response's members, at the top"
        );
        let back: Recorded = serde_json::from_value(json).unwrap();
        assert_eq!(back.stream.as_deref(), Some("run-m0-a1b2c3d4"));
        assert_eq!(back.response, ModelResponse::text("hi"));

        // Not streamed: the record is the bare response, byte for byte, as a build without streaming
        // would have written it (a rolling deploy reads it either way).
        let plain = Recorded {
            response: ModelResponse::text("hi"),
            stream: None,
            notes: Vec::new(),
            seen: None,
            call: None,
            own_order: Vec::new(),
            reports: Vec::new(),
            sessions_open: None,
            offered: Vec::new(),
            carried: Vec::new(),
            loaders: None,
            task_loaded: Vec::new(),
            grew: false,
            fixed: None,
            added: Vec::new(),
            fixed_system: None,
            words: None,
            action: None,
            request: None,
        };
        assert_eq!(serde_json::to_value(&plain).unwrap(), bare);

        // With notes the record has them beside the response; an older reader of the record ignores
        // the member, and a record without it reads as no notes.
        let noted = Recorded {
            response: ModelResponse::text("hi"),
            stream: None,
            notes: vec![ToolNote::new("relay__search").reporting_steps()],
            seen: None,
            call: None,
            own_order: Vec::new(),
            reports: Vec::new(),
            sessions_open: None,
            offered: Vec::new(),
            carried: Vec::new(),
            loaders: None,
            task_loaded: Vec::new(),
            grew: false,
            fixed: None,
            added: Vec::new(),
            fixed_system: None,
            words: None,
            action: None,
            request: None,
        };
        let json = serde_json::to_value(&noted).unwrap();
        assert_eq!(
            json["notes"],
            json!([{"tool": "relay__search", "reports_step": true}])
        );
        let back: Recorded = serde_json::from_value(json).unwrap();
        assert_eq!(back.notes, noted.notes);
        assert!(old.notes.is_empty());

        // The call's id for its usage report is beside the response, and absent from an old record.
        assert_eq!(old.call, None);
        let reported = Recorded {
            response: ModelResponse::text("hi"),
            stream: None,
            notes: Vec::new(),
            seen: None,
            call: Some("run-c0-a1b2c3d4".into()),
            own_order: Vec::new(),
            reports: Vec::new(),
            sessions_open: None,
            offered: Vec::new(),
            carried: Vec::new(),
            loaders: None,
            task_loaded: Vec::new(),
            grew: false,
            fixed: None,
            added: Vec::new(),
            fixed_system: None,
            words: None,
            action: None,
            request: None,
        };
        let json = serde_json::to_value(&reported).unwrap();
        assert_eq!(json["call"], "run-c0-a1b2c3d4");
        let back: Recorded = serde_json::from_value(json).unwrap();
        assert_eq!(back.call.as_deref(), Some("run-c0-a1b2c3d4"));

        // The reports a request was given (ADR 0045, slice 3) are beside the response, and a record
        // without them, which every journal from before slice 3 is, reads as none.
        assert!(old.reports.is_empty());
        assert_eq!(old.sessions_open, None);
        assert!(!plain_json_has_reports(&reported));
        let round = RunId::new();
        let told = Recorded {
            response: ModelResponse::text("hi"),
            stream: None,
            notes: Vec::new(),
            seen: Some(4),
            call: None,
            own_order: Vec::new(),
            reports: vec![RoundReport {
                session: RunId::new(),
                round,
                output: ToolOutput::text("session s: round 1\nreport: done\n"),
            }],
            sessions_open: Some(true),
            offered: Vec::new(),
            carried: Vec::new(),
            loaders: None,
            task_loaded: Vec::new(),
            grew: false,
            fixed: None,
            added: Vec::new(),
            fixed_system: None,
            words: None,
            action: None,
            request: None,
        };
        let json = serde_json::to_value(&told).unwrap();
        assert_eq!(json["sessions_open"], true);
        let back: Recorded = serde_json::from_value(json).unwrap();
        assert_eq!(back.reports.len(), 1);
        assert_eq!(back.reports[0].round, round);
        assert_eq!(back.sessions_open, Some(true));

        // The recorded request (ADR 0087 decision 7) is beside the response, and absent from an old
        // record, which reads as none.
        assert_eq!(old.request, None);
        let request = RecordedRequest {
            turn: 0,
            system: Some(adam_runtime::blob_id(b"You are a test agent.")),
            tools: adam_runtime::blob_id(b"[]"),
            date: None,
        };
        let with_request = Recorded {
            request: Some(request.clone()),
            ..plain
        };
        let json = serde_json::to_value(&with_request).unwrap();
        assert_eq!(json["request"]["turn"], 0);
        let back: Recorded = serde_json::from_value(json).unwrap();
        assert_eq!(back.request, Some(request));
    }

    fn plain_json_has_reports(record: &Recorded) -> bool {
        let json = serde_json::to_value(record).unwrap();
        json.get("reports").is_some() || json.get("sessions_open").is_some()
    }

    /// The report of a round is appended as a call and its result, the same bytes to the request
    /// and to the history, under an id made from the round.
    #[test]
    fn a_report_is_a_read_call_and_its_result() {
        let (session, round) = (RunId::new(), RunId::new());
        let reports = vec![RoundReport {
            session,
            round,
            output: ToolOutput::text("the words"),
        }];
        let messages = report_messages(&reports, true);
        assert_eq!(messages.len(), 2);
        let id = report_call_id(round);
        assert!(id.starts_with("report_") && id.len() == 7 + 32, "{id}");
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        match &messages[0] {
            Message::Assistant { tool_calls, .. } => {
                assert_eq!(tool_calls.len(), 1);
                assert_eq!(tool_calls[0].name, SUBAGENT_READ);
                assert_eq!(tool_calls[0].id, id);
                assert_eq!(tool_calls[0].arguments["session"], session.to_string());
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            &messages[1],
            Message::Tool { call_id, content, is_error: false, .. }
                if *call_id == id && content == "the words"
        ));
        assert_eq!(
            serde_json::to_string(&messages).unwrap(),
            serde_json::to_string(&report_messages(&reports, true)).unwrap()
        );
    }

    #[test]
    fn a_call_id_names_the_run_the_turn_and_the_try() {
        let run = RunId::new();
        let (first, again) = (call_id(run, 3), call_id(run, 3));
        assert!(first.starts_with(&format!("{run}-c3-")), "{first}");
        assert_ne!(first, again, "a call made again is another call");
        assert!(first.len() <= adam_runtime::MAX_USAGE_CALL_BYTES);
        assert_eq!(old_call_id(run, 3), old_call_id(run, 3));
    }

    #[test]
    fn a_stream_id_names_the_run_the_turn_and_the_try() {
        let run = RunId::new();
        let (first, again) = (stream_id(run, 3), stream_id(run, 3));
        assert!(first.starts_with(&format!("{run}-m3-")), "{first}");
        assert_ne!(first, again, "a retry of the turn is another stream");
        assert!(first.len() <= adam_runtime::MAX_STREAM_ID_BYTES);
        assert!(first.is_ascii());
    }

    /// Journals written before hints and classes existed still decode.
    #[test]
    fn old_journal_records_decode() {
        let old: ModelFailure =
            serde_json::from_value(json!({"retryable": true, "message": "boom"})).unwrap();
        assert!(old.retryable);
        assert_eq!(old.retry_after_ms, None);
        assert_eq!(old.class, None);
        // And a new record round-trips.
        let new = ModelFailure::from(ModelError::transient("x"));
        let back: ModelFailure =
            serde_json::from_value(serde_json::to_value(&new).unwrap()).unwrap();
        assert_eq!(back.class, new.class);
    }
}

mod admission_tests {
    use super::*;
    use adam_model::MockModel;

    /// An admission that admits everything and records each ask, so a test can see what the loop
    /// asked for and under which conversation.
    #[derive(Default)]
    struct Recorder {
        asks: Cell<Vec<(Pool, String, u32)>>,
    }

    impl Recorder {
        fn asks(&self) -> Vec<(Pool, String, u32)> {
            self.asks.get()
        }
    }

    #[async_trait]
    impl Admission for Recorder {
        async fn admit(&self, ask: Ask) -> Result<Permit, Refused> {
            let conversation = ask.conversation.as_str().to_owned();
            self.asks
                .with(|state| state.push((ask.pool, conversation, ask.units)));
            Ok(Permit::new(ask.pool, ask.conversation, ask.units, || {}))
        }

        fn snapshot(&self) -> adam_budget::Usage {
            adam_budget::Usage::default()
        }
    }

    fn agent(admission: Option<DynAdmission>) -> LlmAgent {
        let model: DynModel = Arc::new(MockModel::new());
        match admission {
            Some(admission) => LlmAgent::builder("t", model, "m")
                .admission(admission)
                .build(),
            None => LlmAgent::builder("t", model, "m").build(),
        }
    }

    /// A tool call asks the process's tool pool for one seat, under the run's conversation.
    #[tokio::test]
    async fn a_tool_call_takes_a_seat_of_the_tool_pool() {
        let recorder = Arc::new(Recorder::default());
        let admission: DynAdmission = Arc::clone(&recorder) as DynAdmission;
        let agent = agent(Some(admission));
        let seat = agent.seat_tool(ConversationId::new("talk")).await;
        assert!(seat.is_some(), "a pool with room admits the call");
        drop(seat);
        assert_eq!(
            recorder.asks(),
            [(Pool::ToolCalls, "talk".to_owned(), 1)].to_vec()
        );
    }

    /// An agent with no admission asks nobody: the host that sets no ceiling is the ceiling.
    #[tokio::test]
    async fn a_call_without_an_admission_takes_no_seat() {
        let agent = agent(None);
        assert!(
            agent.seat_tool(ConversationId::new("talk")).await.is_none(),
            "nothing is asked"
        );
    }

    /// Every model call asks the model pool first, under the root run the request names, so every
    /// turn and every child call of one conversation counts together.
    #[tokio::test]
    async fn a_model_call_takes_a_seat_of_the_model_pool() {
        let recorder = Arc::new(Recorder::default());
        let admission: DynAdmission = Arc::clone(&recorder) as DynAdmission;
        let model: DynModel = Arc::new(MockModel::new());
        let gate = crate::gate::admitted(model, Some(&admission), "t");
        let mut req = ModelRequest::new("m");
        req.run = Some("root-run".to_owned());
        // The mock's answer is the mock's business; the seat is what this proves.
        let _ = gate.complete(req).await;
        let asks = recorder.asks();
        assert_eq!(asks.len(), 1, "{asks:?}");
        assert_eq!(asks[0].0, Pool::ModelCalls);
        assert_eq!(asks[0].1, "root-run");
        assert_eq!(asks[0].2, 1);
        // A request that names no run is counted under the agent's name.
        let _ = gate.complete(ModelRequest::new("m")).await;
        assert_eq!(recorder.asks()[1].1, "t");
    }
}

mod artifact_ref_tests {
    use super::*;

    fn reference(name: &str, id: Option<&str>, bytes: Option<u64>) -> ArtifactRef {
        ArtifactRef {
            id: id.map(str::to_owned),
            name: name.to_owned(),
            mime_type: None,
            bytes,
        }
    }

    fn names(refs: &[ArtifactRef]) -> Vec<&str> {
        refs.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn a_replaced_reference_keeps_its_position() {
        let mut refs = vec![
            reference("x", None, None),
            reference("plan", Some("p"), None),
            reference("y", None, None),
        ];
        add_artifact_refs(&mut refs, vec![reference("plan2", Some("p"), None)]);
        assert_eq!(names(&refs), ["x", "plan2", "y"]);
    }

    #[test]
    fn two_of_one_id_in_one_call_are_one_entry_with_the_second() {
        let mut refs = vec![reference("x", None, None)];
        add_artifact_refs(
            &mut refs,
            vec![
                reference("a", Some("p"), None),
                reference("b", Some("p"), None),
            ],
        );
        assert_eq!(names(&refs), ["x", "b"]);
    }

    #[test]
    fn a_file_reference_never_replaces_and_is_never_replaced() {
        let mut refs = vec![reference("plan", Some("p"), None)];
        add_artifact_refs(&mut refs, vec![reference("logo", Some("p"), Some(10))]);
        assert_eq!(names(&refs), ["plan", "logo"], "both kept");
        assert_eq!(refs[1].id, None);
        assert_eq!(files_kept(&refs), 10, "the bytes count once");
        add_artifact_refs(&mut refs, vec![reference("plan2", Some("p"), None)]);
        assert_eq!(names(&refs), ["plan2", "logo"]);
    }
}

mod compaction_gate_tests {
    use super::*;
    use crate::compaction::Compaction;
    use adam_model::MockModel;

    fn agent(max_history_tokens: u32) -> LlmAgent {
        let model: DynModel = Arc::new(MockModel::new());
        LlmAgent::builder("t", model, "m")
            .limits(Limits {
                max_history_tokens,
                ..Limits::default()
            })
            .build()
    }

    /// An agent with one tool and a sentence of instructions, at a limit of `limit` calls.
    fn built(limit: usize) -> LlmAgent {
        let model: DynModel = Arc::new(MockModel::new());
        LlmAgent::builder("t", model, "m")
            .instructions("be brief")
            .max_parallel(limit)
            .tool(crate::FnTool::raw(
                "a",
                "a",
                json!({"type": "object", "properties": {}}),
                |_ctx, _args| async { Ok::<_, crate::ToolError>(crate::ToolOutput::text("a")) },
            ))
            .build()
    }

    /// The budget of a request counts what the loop adds above a limit of one: the property in each
    /// schema and the sentence of the instructions.
    #[test]
    fn the_fixed_part_of_a_request_counts_the_injected_order() {
        let one = built(1).fixed_chars();
        let ten = built(10).fixed_chars();
        let mut specs = built(10).specs.clone();
        order::prepare(&mut specs, true);
        let injected = serde_json::to_string(&specs).unwrap().chars().count()
            - serde_json::to_string(&built(10).specs)
                .unwrap()
                .chars()
                .count();
        assert!(injected > 0);
        assert_eq!(
            ten - one,
            injected + order::INSTRUCTION.chars().count() + 2,
            "the property and the sentence (after a blank line) are counted"
        );
    }

    /// A history of `turns` turns whose results are `size` letters, and `turns` model turns made.
    fn history(turns: usize, size: usize) -> Conversation {
        let mut state = Conversation::new("task");
        for n in 0..turns {
            Arc::make_mut(&mut state.messages).push(Message::Assistant {
                extra_content: None,
                content: vec![],
                tool_calls: vec![adam_model::ToolCall {
                    id: format!("c{n}"),
                    name: "t".into(),
                    arguments: json!({}),
                    ..Default::default()
                }],
                reasoning: None,
                provider: None,
            });
            Arc::make_mut(&mut state.messages)
                .push(Message::tool_result(format!("c{n}"), "x".repeat(size)));
        }
        state.turns = u32::try_from(turns).unwrap();
        state
    }

    fn reported(state: &mut Conversation, input_tokens: u64) {
        state.last_prompt = Some(PromptSize {
            input_tokens,
            messages: state.messages.len(),
        });
    }

    fn made(turn: u32) -> Compaction {
        Compaction {
            turn,
            dropped_turns: 2,
            reason: CompactionReason::Budget,
            summarised: true,
            sessions: false,
            rejected: None,
            skills: vec![],
            pointers: vec![],
            pinned: vec![],
            carried: false,
        }
    }

    fn carried(turn: u32) -> Compaction {
        Compaction {
            carried: true,
            ..made(turn)
        }
    }

    #[test]
    fn a_history_that_has_reached_the_budget_exactly_is_due() {
        let agent = agent(2000);
        let mut state = history(12, 40);
        reported(&mut state, 1999);
        assert!(!agent.compaction_due(&state));
        reported(&mut state, 2000);
        assert!(agent.compaction_due(&state));
    }

    #[test]
    fn no_second_compaction_is_due_at_the_turn_of_the_first() {
        let agent = agent(2000);
        let mut state = history(12, 40);
        reported(&mut state, 5000);
        state.compactions = vec![made(state.turns)];
        assert!(!agent.compaction_due(&state));
        state.compactions = vec![made(state.turns - 1)];
        assert!(agent.compaction_due(&state));
        // What an earlier run compacted at a turn of that number says nothing about this one.
        state.compactions = vec![carried(state.turns)];
        assert!(agent.compaction_due(&state));
    }

    #[test]
    fn a_failed_summary_is_tried_again_after_eight_turns() {
        let agent = agent(2000);
        let mut state = history(12, 40);
        reported(&mut state, 5000);
        state.compact_failed = Some(state.turns - (RETRY_AFTER_TURNS - 1));
        assert!(!agent.compaction_due(&state));
        state.compact_failed = Some(state.turns - RETRY_AFTER_TURNS);
        assert!(agent.compaction_due(&state));
    }

    #[test]
    fn eight_compactions_are_the_most_a_run_makes() {
        let agent = agent(2000);
        let mut state = history(12, 40);
        reported(&mut state, 5000);
        state.compactions = vec![made(0); MAX_COMPACTIONS - 1];
        assert!(agent.cut_for(&state, CompactionReason::Budget).is_some());
        assert!(agent.cut_for(&state, CompactionReason::Overflow).is_some());
        state.compactions = vec![made(0); MAX_COMPACTIONS];
        assert!(agent.cut_for(&state, CompactionReason::Budget).is_none());
        assert!(agent.cut_for(&state, CompactionReason::Overflow).is_none());
        // The record a continued run carries is not one of its own eight.
        state.compactions = vec![made(0); MAX_COMPACTIONS - 1];
        state.compactions.insert(0, carried(0));
        assert!(agent.cut_for(&state, CompactionReason::Budget).is_some());
        assert!(agent.cut_for(&state, CompactionReason::Overflow).is_some());
        state.compactions.push(made(0));
        assert!(agent.cut_for(&state, CompactionReason::Budget).is_none());
        assert!(agent.cut_for(&state, CompactionReason::Overflow).is_none());
    }

    #[test]
    fn a_rejection_cuts_by_the_estimate_when_it_is_smaller_than_the_budget() {
        let agent = agent(100_000);
        let state = history(12, 400);
        let estimate = agent.estimated_tokens(&state);
        assert!(estimate < 25_000, "{estimate}");
        let cut = agent.cut_for(&state, CompactionReason::Overflow).unwrap();
        assert_eq!(
            Some(cut),
            compaction::cut_point(&state.messages, estimate),
            "a quarter of what the history is, not of what it may be"
        );
        let by_budget = agent.cut_for(&state, CompactionReason::Budget).unwrap();
        assert!(cut.dropped_turns > by_budget.dropped_turns);
    }

    #[test]
    fn a_compaction_that_would_leave_the_request_over_the_budget_is_not_due() {
        // Each turn is about a thousand tokens, and the newest one stays.
        let mut state = history(12, 4000);
        let over = agent(900);
        reported(&mut state, 20_000);
        assert!(over.estimated_tokens(&state) >= 900);
        assert!(over.cut_for(&state, CompactionReason::Budget).is_some());
        assert!(
            !over.compaction_due(&state),
            "the tail alone is over the budget"
        );
        // The built-in `current_time` tool is part of every request, so the room is 1,200.
        let room = agent(1200);
        assert!(room.compaction_due(&state), "the tail fits");
    }
}

mod session_instructions_tests {
    use super::*;

    /// A session's `instructions` follow the folder's, under a heading that says where they come
    /// from and that the text above wins (ADR 0054, decision 4). Nothing is added without them.
    #[test]
    fn a_sessions_instructions_follow_the_folders_under_a_heading() {
        let config = adam_runtime::SessionConfig::from_value(serde_json::json!({
            "instructions": "Answer in one paragraph."
        }))
        .expect("a config");
        let out = with_session_instructions(Some("You are the coder.".into()), Some(&config))
            .expect("a system");
        assert!(out.starts_with("You are the coder."), "{out}");
        assert!(
            out.contains("Instructions from the parent agent or the person"),
            "{out}"
        );
        assert!(out.ends_with("Answer in one paragraph."), "{out}");

        // No session, and a session that asks for nothing: the folder's text alone, no heading.
        assert_eq!(
            with_session_instructions(Some("You are the coder.".into()), None),
            Some("You are the coder.".into())
        );
        let none =
            adam_runtime::SessionConfig::from_value(serde_json::json!({})).expect("a config");
        assert_eq!(
            with_session_instructions(Some("You are the coder.".into()), Some(&none)),
            Some("You are the coder.".into())
        );
    }

    /// A fixed catalog, for the composition: the folder's own selection, or a session's names.
    struct Fixed;

    impl crate::catalog::SkillCatalog for Fixed {
        fn section(&self, selected: Option<&[String]>) -> String {
            match selected {
                None => "catalog: alpha, beta".to_owned(),
                Some(names) => format!("catalog: {}", names.join(", ")),
            }
        }
    }

    /// The prompt is `system_prompt`'s: the folder's text, the catalog for the session's `skills`,
    /// the tail, then the session's `instructions` under their heading (ADR 0054, slice 7). A
    /// root names no selection, so its prompt is the whole folder's; a narrowed session changes
    /// only the catalog, and the folder's part stays first (ADR 0044's prefix).
    #[test]
    fn a_sessions_skills_narrow_the_catalog_and_the_text_follows_it() {
        let model: DynModel = Arc::new(adam_model::MockModel::new());
        let agent = LlmAgent::builder("a", model, "m")
            .instructions("You are the coder.")
            .skill_catalog(Fixed)
            .prompt_tail("Child sessions guide.")
            .build();
        let root = agent.system_for(None).expect("a prompt");
        assert!(root.starts_with("You are the coder."), "{root}");
        assert!(root.contains("catalog: alpha, beta"), "{root}");
        assert!(root.ends_with("Child sessions guide."), "{root}");
        let config = adam_runtime::SessionConfig::from_value(serde_json::json!({
            "skills": ["alpha"],
            "instructions": "Answer in one paragraph."
        }))
        .expect("a config");
        let out = agent.system_for(Some(&config)).expect("a prompt");
        // ADR 0044's prefix: everything the root's prompt holds before the catalog is the
        // session's too, unchanged, and only the catalog differs after it.
        let before_catalog = root
            .split("catalog:")
            .next()
            .expect("the root has a catalog");
        assert!(out.starts_with(before_catalog), "{out}");
        assert!(out.contains("catalog: alpha\n"), "{out}");
        assert!(!out.contains("beta"), "{out}");
        assert!(out.ends_with("Answer in one paragraph."), "{out}");
        assert!(
            out.contains("Instructions from the parent agent or the person"),
            "{out}"
        );
    }
}

/// The spans of a model call and a tool call ([ANR-1346]): their fields, and what is never one.
///
/// [ANR-1346]: https://github.com/vymalo/another-adam-rs/issues
mod call_span_tests {
    use super::{model_span, tool_span};
    use adam_cell::Cell;
    use std::sync::Arc;
    use tracing_subscriber::fmt::MakeWriter;

    /// A writer the test reads back: what the subscriber rendered.
    #[derive(Clone, Default)]
    struct Captured(Arc<Cell<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.with(|state| state.extend_from_slice(buf));
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Captured {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    /// What the span `make` builds renders, as text.
    ///
    /// The span must be created **inside** the subscriber's scope: a span created with no
    /// dispatcher installed is disabled at its callsite, and `in_scope` then writes nothing. That
    /// is why the builder is a closure and not a `Span` — nextest runs each test in its own
    /// process, so a test that relied on another test's global subscriber would fail there.
    fn rendered(make: impl FnOnce() -> tracing::Span) -> String {
        let sink = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .with_span_events(tracing_subscriber::fmt::format::FmtSpan::FULL)
            .with_max_level(tracing::Level::INFO)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            make().in_scope(|| {});
        });
        let bytes = sink.0.get();
        String::from_utf8(bytes).expect("utf-8")
    }

    #[test]
    fn a_model_span_names_the_alias_and_holds_no_content() {
        let text = rendered(|| model_span("some-alias", false));
        assert!(text.contains("adam.model"), "{text}");
        assert!(text.contains("some-alias"), "{text}");
        // A prompt, a message, a tool spec or an answer is never a field.
        for forbidden in [
            "prompt", "system", "messages", "tools=", "answer", "content",
        ] {
            assert!(!text.contains(forbidden), "{forbidden} in {text}");
        }
    }

    #[test]
    fn a_tool_span_names_the_tool_and_holds_no_arguments() {
        let text = rendered(|| tool_span("read_file"));
        assert!(text.contains("adam.tool"), "{text}");
        assert!(text.contains("read_file"), "{text}");
        for forbidden in ["args", "arguments", "output", "content"] {
            assert!(!text.contains(forbidden), "{forbidden} in {text}");
        }
    }
}

mod own_model_tests {
    use super::*;
    use adam_model::MockModel;

    fn agent_with_fallback() -> LlmAgent {
        let model: DynModel = Arc::new(MockModel::new());
        LlmAgent::builder("t", model, "base")
            .model_fallback(ModelBinding::new("lite", 2048))
            .build()
    }

    fn naming(alias: &str) -> Conversation {
        let mut state = Conversation::new("work");
        state
            .context
            .insert(MODEL_CONTEXT_KEY.to_owned(), json!({ "model": alias }));
        state
    }

    /// A run that already switched to the fallback and whose person then picks an own model is on the own model: the earlier
    /// switch does not win over the pick, because a platform model would be charged to us (ADR 0137).
    #[test]
    fn a_pick_of_an_own_model_wins_over_an_earlier_switch() {
        let agent = agent_with_fallback();
        let mut state = naming("own.openai.gpt-4.1");
        state.model_switch = Some(ModelSwitch {
            from: "base".into(),
            to: "lite".into(),
            turn: 1,
        });
        assert_eq!(agent.live_model(&state).alias, "own.openai.gpt-4.1");
        assert!(agent.on_own_model(&state));
        // Any other pick still follows the switch, as before.
        let mut other = naming("unbound");
        other.model_switch = state.model_switch.clone();
        assert_eq!(agent.live_model(&other).alias, "lite");
        assert!(!agent.on_own_model(&other));
    }
}
