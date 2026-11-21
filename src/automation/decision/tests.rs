use super::*;

fn route_input() -> Value {
    json!({"task":"debug concurrency", "models":[{"id":"z-cheapest"},{"id":"a-expensive"}]})
}

fn local(kind: Kind, input: Value) -> Decision {
    decide(&Config::default(), kind, input, Path::new(".")).unwrap()
}

#[test]
fn six_local_operations_work_without_an_adapter() {
    let route = local(Kind::Route, route_input());
    assert_eq!(route.result["model"], "z-cheapest");
    assert_eq!(route.result["effort"], "high");
    let skills = local(
        Kind::Skills,
        json!({"task":"use /rust-testing", "catalog":[{"name":"rust-testing","path":"skills/rust-testing/SKILL.md"},{"name":"unrelated"}]}),
    );
    assert_eq!(skills.result["selected"][0]["name"], "rust-testing");
    let retrieve = local(
        Kind::Retrieve,
        json!({"query":"router selection", "candidates":[{"id":"c1","source":"router.rs","text":"router selection implementation"}]}),
    );
    assert_eq!(retrieve.result["chunks"][0]["id"], "c1");
    let recall = local(
        Kind::MemoryRecall,
        json!({"query":"Rust tests", "memories":[{"id":"m1","type":"feedback","text":"Always run Rust tests"}]}),
    );
    assert_eq!(recall.result["memories"][0]["id"], "m1");
    let write = local(
        Kind::MemoryWrite,
        json!({"observation":"Always run Rust tests", "dryRun":false}),
    );
    assert_eq!(write.result["action"], "save_new");
    assert_eq!(write.result["applied"], false);
    assert!(write.result["memory"].is_null());
    let compress = local(
        Kind::Compress,
        json!({"window":100, "force":true,"segments":[{"id":"system","role":"system","text":"keep instructions","turn":0},{"id":"old","role":"tool","text":"old tool output","turn":0},{"id":"recent","role":"user","text":"current task","turn":8}]}),
    );
    assert_eq!(compress.result["actions"]["system"], "keep");
    assert_eq!(compress.result["actions"]["old"], "drop");
    assert_eq!(compress.result["actions"]["recent"], "keep");
    for decision in [route, skills, retrieve, recall, write, compress] {
        assert_eq!(decision.source, "rules");
        assert_eq!(decision.calls, 0);
        assert!(decision.error.is_none());
    }
}

#[test]
fn input_boundaries_reject_invalid_or_ambiguous_candidates() {
    for (kind, input) in [
        (
            Kind::Route,
            json!({"task":"route", "models":[{"id":"same"},{"id":"same"}]}),
        ),
        (
            Kind::Route,
            json!({"task":"route", "models":[{"id":"only"}],"candidates":["invented"]}),
        ),
        (
            Kind::Skills,
            json!({"task":"skills", "catalog":[],"dirs":["outside"]}),
        ),
        (
            Kind::Retrieve,
            json!({"query":"query", "candidates":[], "root":"outside"}),
        ),
        (
            Kind::MemoryRecall,
            json!({"query":"query", "memories":[], "limit":0}),
        ),
        (
            Kind::Compress,
            json!({"window":100, "segments":[{"id":"x","role":"tool","text":"x","turn":0,"tokens":u64::MAX},{"id":"y","role":"tool","text":"y","turn":1,"tokens":1}]}),
        ),
    ] {
        assert!(decide(&Config::default(), kind, input, Path::new(".")).is_err());
    }
}

#[test]
fn local_mode_does_not_launch_a_configured_command() {
    let cfg = Config {
        command: vec!["crewdesk-nonexistent-adapter".into()],
        ..Config::default()
    };
    assert!(
        decide(&cfg, Kind::Route, route_input(), Path::new("."))
            .unwrap()
            .error
            .is_none()
    );
}

#[test]
fn secret_sk_marker_needs_key_shape() {
    use super::local::secret;
    for ok in ["task-store", "disk-usage", "risk-based", "sk-short"] {
        assert!(!secret(ok), "{ok}");
    }
    assert!(secret("key sk-proj-abcdefghijklmnopqrstuvwx"));
    assert!(secret("SK-ANT-abcdefghijklmnopqrstuvwx"));
}

#[test]
fn local_memory_and_compression_preserve_control() {
    let secret = local(
        Kind::MemoryWrite,
        json!({"observation":"Remember api_key=secret-value", "dryRun":false}),
    );
    assert_eq!(secret.result["action"], "skip");
    assert!(secret.result["text"].is_null());
    let original = json!({"window":1000,"segments":[{"id":"x","role":"tool","text":"small","turn":0},{"id":"y","role":"assistant","text":"recent","turn":1}]});
    let unchanged = local(Kind::Compress, original);
    assert_eq!(unchanged.result["compact"], false);
    assert!(unchanged.result["segments"].is_null());
}

#[test]
fn local_memory_write_updates_revised_preferences_without_mutating_the_store() {
    let stored = json!({"id":"rust-tests","type":"feedback","text":"Always run Rust tests before committing"});
    for (observation, action, target) in [
        (
            "Always run Rust tests before committing locally",
            "update",
            json!("rust-tests"),
        ),
        (
            "Always run Rust tests before committing",
            "skip",
            Value::Null,
        ),
        (
            "Always prefer Traditional Chinese for user interface labels",
            "save_new",
            Value::Null,
        ),
    ] {
        let request = json!({"observation":observation,"memories":[stored.clone()],"dryRun":false});
        let input = Input::parse(Kind::MemoryWrite, request.clone()).unwrap();
        let decision = local(Kind::MemoryWrite, request);
        assert_eq!(decision.result["action"], action);
        assert_eq!(decision.result["targetId"], target);
        assert_eq!(decision.result["text"], observation);
        assert_eq!(decision.result["applied"], false);
        assert!(decision.result["memory"].is_null());
        validate_result(&input, decision.result).unwrap();
    }
    assert_eq!(stored["text"], "Always run Rust tests before committing");
}

#[cfg(windows)]
fn fixture(script: &str) -> Vec<String> {
    vec![
        "powershell.exe".into(),
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-Command".into(),
        script.into(),
    ]
}
#[cfg(not(windows))]
fn fixture(script: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), script.into()]
}

#[test]
fn unavailable_nonzero_malformed_and_timeout_adapters_fall_back_in_auto() {
    let mut commands = vec![vec!["crewdesk-nonexistent-adapter".into()]];
    #[cfg(windows)]
    commands.extend([
        fixture("exit 7"),
        fixture("[Console]::Out.Write('not json')"),
        fixture("Start-Sleep 30"),
    ]);
    #[cfg(not(windows))]
    commands.extend([
        fixture("exit 7"),
        fixture("printf 'not json'"),
        fixture("sleep 30"),
    ]);
    for (index, command) in commands.into_iter().enumerate() {
        let cfg = Config {
            mode: Mode::Auto,
            command,
            timeout_ms: if index == 3 { 100 } else { 30_000 },
            ..Config::default()
        };
        let result = decide(&cfg, Kind::Route, route_input(), Path::new(".")).unwrap();
        assert_eq!(result.result["model"], "z-cheapest");
        assert!(
            result.error.is_some(),
            "fixture {index} must report fallback reason"
        );
        assert_eq!(result.calls, 0);
    }
}

#[test]
fn strict_mode_errors_and_auto_without_command_falls_back() {
    let strict = Config {
        mode: Mode::Luna,
        ..Config::default()
    };
    assert!(decide(&strict, Kind::Route, route_input(), Path::new(".")).is_err());
    let auto = Config {
        mode: Mode::Auto,
        ..Config::default()
    };
    assert!(
        decide(&auto, Kind::Route, route_input(), Path::new("."))
            .unwrap()
            .error
            .is_some()
    );
    assert!(decide(&auto, Kind::Route, json!({}), Path::new(".")).is_err());
}

#[test]
fn external_success_consumes_the_envelope_and_unknown_model_falls_back() {
    let mut response = local(Kind::Route, route_input());
    response.reasons = vec!["adapter fixture accepted envelope".into()];
    let response = serde_json::to_string(&response).unwrap();
    #[cfg(windows)]
    let script = format!(
        "$r = [Console]::In.ReadToEnd() | ConvertFrom-Json; if ($r.kind -ne 'route' -or $r.mode -ne 'auto' -or $r.input.task -ne 'debug concurrency' -or $r.input.models[0].id -ne 'z-cheapest') {{ exit 8 }}; [Console]::Out.Write('{response}')"
    );
    #[cfg(not(windows))]
    let script = format!(
        "input=$(cat); case \"$input\" in *'\"kind\":\"route\"'*'\"mode\":\"auto\"'*) ;; *) exit 8;; esac; printf '%s' '{response}'"
    );
    let mut cfg = Config {
        mode: Mode::Auto,
        command: fixture(&script),
        timeout_ms: 30_000,
        ..Config::default()
    };
    let accepted = decide(&cfg, Kind::Route, route_input(), Path::new(".")).unwrap();
    assert!(accepted.error.is_none());
    assert_eq!(accepted.reasons, ["adapter fixture accepted envelope"]);

    let invalid = response.replace("z-cheapest", "invented-model");
    #[cfg(windows)]
    let script = format!("[Console]::Out.Write('{invalid}')");
    #[cfg(not(windows))]
    let script = format!("printf '%s' '{invalid}'");
    cfg.command = fixture(&script);
    let fallback = decide(&cfg, Kind::Route, route_input(), Path::new(".")).unwrap();
    assert_eq!(fallback.result["model"], "z-cheapest");
    assert!(
        fallback
            .error
            .as_deref()
            .unwrap()
            .contains("unknown or ineligible model")
    );
}

#[test]
fn output_boundary_rejects_invented_models_skills_chunks_and_memories() {
    for (kind, input, result) in [
        (
            Kind::Route,
            route_input(),
            json!({"model":"invented","effort":"high","fallbackChain":[],"modelProbabilities":null,"effortProbabilities":null}),
        ),
        (
            Kind::Skills,
            json!({"task":"skills","catalog":[{"name":"known"}]}),
            json!({"selected":[{"name":"invented","path":null,"probability":null,"reason":"forced"}],"considered":1}),
        ),
        (
            Kind::Retrieve,
            json!({"query":"query","candidates":[]}),
            json!({"needed":true,"chunks":[{"id":"invented","source":"file","text":"text","startLine":null,"endLine":null,"probability":null}],"tokens":1,"considered":0}),
        ),
        (
            Kind::MemoryRecall,
            json!({"query":"query","memories":[]}),
            json!({"memories":[{"id":"invented","type":"user","text":"text","probability":null}],"considered":0}),
        ),
        (
            Kind::MemoryWrite,
            json!({"observation":"Always test"}),
            json!({"action":"update","type":"user","targetId":"invented","text":"Always test","applied":false,"memory":null}),
        ),
    ] {
        let input = Input::parse(kind, input).unwrap();
        assert!(validate_result(&input, result).is_err());
    }
}

#[test]
fn output_boundary_rejects_writes_and_protected_context_changes() {
    let write = Input::parse(Kind::MemoryWrite, json!({"observation":"Always test"})).unwrap();
    assert!(validate_result(&write,json!({"action":"save_new","type":"user","targetId":null,"text":"Always test","applied":true,"memory":{}})).is_err());
    let compress=Input::parse(Kind::Compress,json!({"window":100,"segments":[{"id":"system","role":"system","text":"instructions","turn":0,"tokens":3}]})).unwrap();
    assert!(validate_result(&compress,json!({"compact":true,"actions":{"system":"drop"},"segments":[],"tokensBefore":3,"tokensAfter":0,"ratioAfter":0.0})).is_err());
}

#[test]
fn controller_provenance_is_optional_and_separate_from_worker_effort() {
    // Local rules never claim a control model.
    for (kind, value) in [
        (Kind::Route, route_input()),
        (Kind::MemoryWrite, json!({"observation":"Always test"})),
    ] {
        let decision = local(kind, value);
        assert!(decision.controller_model.is_none());
        assert!(decision.controller_effort.is_none());
        let serialized = serde_json::to_value(&decision).unwrap();
        assert!(serialized.get("controllerModel").is_none());
        assert!(serialized.get("controllerEffort").is_none());
    }

    // A host-reported controller keeps its own effort while the result carries the worker one.
    let worker_route =
        json!({"task":"debug concurrency", "models":[{"id":"z-cheapest","efforts":["low"]}]});
    let mut response = local(Kind::Route, worker_route.clone());
    assert_eq!(response.result["effort"], "low");
    response.source = "luna".into();
    response.calls = 1;
    response.controller_model = Some(CONTROLLER_MODEL.into());
    response.controller_effort = Some(CONTROLLER_EFFORT.into());
    let serialized = serde_json::to_value(&response).unwrap();
    assert_eq!(serialized["controllerModel"], "gpt-6-luna");
    assert_eq!(serialized["controllerEffort"], "high");
    assert_ne!(
        serialized["result"]["effort"],
        serialized["controllerEffort"]
    );

    let request = worker_route;
    #[cfg(windows)]
    let script = format!(
        "[Console]::Out.Write('{}')",
        serde_json::to_string(&response).unwrap()
    );
    #[cfg(not(windows))]
    let script = format!(
        "printf '%s' '{}'",
        serde_json::to_string(&response).unwrap()
    );
    let accepted = decide(
        &Config {
            mode: Mode::Luna,
            command: fixture(&script),
            timeout_ms: 30_000,
            ..Config::default()
        },
        Kind::Route,
        request,
        Path::new("."),
    )
    .unwrap();
    assert_eq!(accepted.controller_model.as_deref(), Some(CONTROLLER_MODEL));
    assert_eq!(
        accepted.controller_effort.as_deref(),
        Some(CONTROLLER_EFFORT)
    );
    assert_eq!(accepted.result["effort"], "low");
    assert_eq!(accepted.calls, 1);
}

#[test]
fn the_boundary_rejects_claimed_controller_metadata_it_cannot_vouch_for() {
    let base = local(Kind::Route, route_input());
    let original = serde_json::to_string(&base).unwrap();
    let cases = [
        // Unknown controller model.
        original.replace(
            "\"calls\":0",
            "\"calls\":1,\"controllerModel\":\"other-model\",\"controllerEffort\":\"high\"",
        ),
        // Wrong controller effort, e.g. the worker effort reused for the controller.
        original.replace(
            "\"calls\":0",
            "\"calls\":1,\"controllerModel\":\"gpt-6-luna\",\"controllerEffort\":\"low\"",
        ),
        // Half a provenance claim.
        original.replace("\"calls\":0", "\"calls\":1,\"controllerEffort\":\"high\""),
        original.replace(
            "\"calls\":0",
            "\"calls\":1,\"controllerModel\":\"gpt-6-luna\"",
        ),
        // Provenance without any adapter call.
        original.replace(
            "\"calls\":0",
            "\"controllerModel\":\"gpt-6-luna\",\"controllerEffort\":\"high\"",
        ),
    ];
    for response in cases {
        #[cfg(windows)]
        let script = format!("[Console]::Out.Write('{}')", response.replace('\'', "''"));
        #[cfg(not(windows))]
        let script = format!("printf '%s' '{}'", response.replace('\'', "'\\''"));
        let config = Config {
            mode: Mode::Luna,
            command: fixture(&script),
            timeout_ms: 30_000,
            ..Config::default()
        };
        assert!(
            decide(&config, Kind::Route, route_input(), Path::new(".")).is_err(),
            "{response}"
        );
    }
}

#[test]
fn adapters_cannot_echo_secret_observations_even_when_skipping() {
    let observation = "Remember api_key=secret-value";
    for location in ["text", "reasons", "error", "missing_adapter"] {
        let mut response = local(Kind::MemoryWrite, json!({"observation": observation}));
        match location {
            "text" => response.result["text"] = json!(observation),
            "reasons" => response.reasons = vec![observation.into()],
            "error" => response.error = Some(observation.into()),
            _ => {}
        }
        let response = serde_json::to_string(&response).unwrap();
        #[cfg(windows)]
        let command = fixture(&format!("[Console]::Out.Write('{response}')"));
        #[cfg(not(windows))]
        let command = fixture(&format!("printf '%s' '{response}'"));
        let command = if location == "missing_adapter" {
            vec!["crewdesk-missing-secret-adapter".into()]
        } else {
            command
        };
        for mode in [Mode::Auto, Mode::Luna] {
            let config = Config {
                mode,
                command: command.clone(),
                timeout_ms: 30_000,
                ..Config::default()
            };
            let result = decide(
                &config,
                Kind::MemoryWrite,
                json!({"observation":observation}),
                Path::new("."),
            );
            if mode == Mode::Auto {
                let result = result.unwrap();
                assert!(
                    result
                        .error
                        .as_deref()
                        .unwrap()
                        .starts_with("secret observation skipped before calling")
                );
                assert!(result.result["text"].is_null());
                assert!(
                    !serde_json::to_string(&result)
                        .unwrap()
                        .contains("secret-value")
                );
            } else {
                let error = format!("{:#}", result.unwrap_err());
                assert!(error.contains("secret observation is rejected before calling"));
                assert!(!error.contains("secret-value"));
            }
        }
    }
}

#[test]
fn adapters_cannot_understate_retrieval_or_summary_tokens() {
    let retrieve = Input::parse(
        Kind::Retrieve,
        json!({"query":"rust","candidates":[{"id":"c1","source":"lib.rs","text":"rust tests"}]}),
    )
    .unwrap();
    let mut result = json!({"needed":true,"chunks":[{"id":"c1","source":"lib.rs","text":"rust tests","probability":null}],"tokens":0,"considered":1});
    assert!(validate_result(&retrieve, result.clone()).is_err());
    result["tokens"] = json!(local::estimate_tokens("rust tests"));
    validate_result(&retrieve, result).unwrap();

    let compress = Input::parse(Kind::Compress, json!({"window":100,"segments":[{"id":"old","role":"assistant","text":"old assistant output repeated","turn":0,"tokens":20},{"id":"new","role":"user","text":"now","turn":8,"tokens":1}]})).unwrap();
    let mut result = json!({"compact":true,"actions":{"old":"summarize","new":"keep"},"segments":[{"id":"old","role":"assistant","text":"summary","turn":0,"tokens":0,"pinned":false},{"id":"new","role":"user","text":"now","turn":8,"tokens":1,"pinned":false}],"tokensBefore":21,"tokensAfter":1,"ratioAfter":0.01});
    assert!(validate_result(&compress, result.clone()).is_err());
    result["segments"][0]["tokens"] = json!(local::estimate_tokens("summary"));
    result["tokensAfter"] = json!(3);
    result["ratioAfter"] = json!(0.03);
    validate_result(&compress, result).unwrap();
}

#[test]
fn every_local_result_obeys_the_adapter_contract() {
    for (kind, value) in [
        (Kind::Route, route_input()),
        (
            Kind::Skills,
            json!({"task":"rust","catalog":[{"name":"rust-testing","description":"rust testing"}]}),
        ),
        (
            Kind::Retrieve,
            json!({"query":"find route","candidates":[{"id":"c","source":"route.rs","text":"find route"}]}),
        ),
        (
            Kind::MemoryRecall,
            json!({"query":"rust","memories":[{"id":"m","text":"rust tests"}]}),
        ),
        (Kind::MemoryWrite, json!({"observation":"Always test"})),
        (
            Kind::Compress,
            json!({"window":100,"force":true,"segments":[{"id":"old","role":"tool","text":"old","turn":0},{"id":"new","role":"user","text":"new","turn":9}]}),
        ),
    ] {
        let input = Input::parse(kind, value).unwrap();
        let (result, _) = local::result(&input);
        validate_result(&input, result).unwrap();
    }
}
