//! Controller model selection: the configured selection must reach the adapter request and the
//! trusted provenance, and must never be confused with the worker effort in `result.effort`.
use super::*;
use crate::automation::decision::Decision;

fn route_input() -> Value {
    json!({"task":"debug concurrency", "models":[{"id":"z-cheapest"},{"id":"a-expensive"}]})
}

fn local(kind: Kind, input: Value) -> Decision {
    decide(&Config::default(), kind, input, Path::new(".")).unwrap()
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

/// An adapter fixture that fails unless the request it received carries the expected select
/// selection, then answers with a Decision envelope claiming `claim` provenance.
fn controller_fixture(model: &str, effort: &str, claim: bool) -> Vec<String> {
    let mut response = local(Kind::Route, route_input());
    response.source = "luna".into();
    response.calls = 1;
    if claim {
        response.controller_model = Some(model.to_owned());
        response.controller_effort = Some(effort.to_owned());
    }
    let response = serde_json::to_string(&response).unwrap();
    #[cfg(windows)]
    {
        let script = format!(
            "$r = [Console]::In.ReadToEnd() | ConvertFrom-Json; if ($r.controller.model -ne '{model}' -or $r.controller.effort -ne '{effort}') {{ exit 8 }}; [Console]::Out.Write('{response}')",
            response = response.replace('\'', "''")
        );
        fixture(&script)
    }
    #[cfg(not(windows))]
    {
        // serde_json sorts object keys, so accept either key order but still
        // require both values inside the same `controller` object.
        let model_first =
            format!("\"controller\":{{\"model\":\"{model}\",\"effort\":\"{effort}\"}}");
        let effort_first =
            format!("\"controller\":{{\"effort\":\"{effort}\",\"model\":\"{model}\"}}");
        let script = format!(
            "input=$(cat); case \"$input\" in *'{model_first}'*|*'{effort_first}'*) ;; *) exit 8;; esac; printf '%s' '{response}'",
            response = response.replace('\'', "'\\''")
        );
        fixture(&script)
    }
}

fn controller_config(model: &str, effort: &str, claim: bool) -> Config {
    Config {
        mode: Mode::Luna,
        command: controller_fixture(model, effort, claim),
        timeout_ms: 30_000,
        controller_model: model.to_owned(),
        controller_effort: effort.to_owned(),
    }
}

#[test]
fn every_documented_controller_selection_travels_to_the_adapter_and_back() {
    assert_eq!(
        CONTROLLER_MODELS,
        ["gpt-6-luna", "gpt-6.1-sol", "gpt-6.1-terra", "gpt-6-astra"],
        "the documented control models are a fixed allowlist"
    );
    assert_eq!(
        CONTROLLER_EFFORTS,
        ["low", "medium", "high", "xhigh", "max"],
        "the documented control efforts are a fixed allowlist"
    );
    let mut seen = Vec::new();
    for model in CONTROLLER_MODELS {
        for effort in CONTROLLER_EFFORTS {
            let decision = decide(
                &controller_config(model, effort, true),
                Kind::Route,
                route_input(),
                Path::new("."),
            )
            .unwrap_or_else(|error| panic!("{model}/{effort}: {error:#}"));
            assert_eq!(decision.controller_model.as_deref(), Some(*model));
            assert_eq!(decision.controller_effort.as_deref(), Some(*effort));
            assert_eq!(decision.calls, 1);
            // The worker effort from the decision result is unrelated to the controller effort.
            assert_eq!(decision.result["effort"], "high", "worker effort");
            let serialized = serde_json::to_value(&decision).unwrap();
            assert_eq!(serialized["controllerModel"], *model);
            assert_eq!(serialized["controllerEffort"], *effort);
            seen.push(format!("{model}/{effort}"));
        }
    }
    assert_eq!(
        seen.len(),
        20,
        "three new models times five efforts are the 15 new combinations, plus the five \
         retained gpt-6-luna combinations"
    );
}

#[test]
fn the_default_selection_stays_luna_at_high_and_a_legacy_adapter_may_omit_it() {
    let default = Config::default();
    assert_eq!(default.controller_model, "gpt-6-luna");
    assert_eq!(default.controller_effort, "high");
    // A config file written before the selection existed keeps the documented default.
    let parsed: Config =
        serde_json::from_str(r#"{"mode":"local","command":[],"timeout_ms":5000}"#).unwrap();
    assert_eq!(parsed, default);
    // The default selection is confirmed by an ordinary explicit provenance claim.
    let decision = decide(
        &controller_config("gpt-6-luna", "high", true),
        Kind::Route,
        route_input(),
        Path::new("."),
    )
    .unwrap();
    assert_eq!(decision.controller_model.as_deref(), Some("gpt-6-luna"));
    assert_eq!(decision.controller_effort.as_deref(), Some("high"));
    // A non-default selection cannot be silently ignored by an adapter that omits identity.
    for (model, effort) in [
        ("gpt-6.1-sol", "high"),
        ("gpt-6-luna", "max"),
        ("gpt-6-astra", "low"),
    ] {
        let error = decide(
            &controller_config(model, effort, false),
            Kind::Route,
            route_input(),
            Path::new("."),
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("did not report controller provenance"),
            "{model}/{effort}: {error:#}"
        );
    }
}

#[test]
fn unsupported_controller_selections_are_refused_before_the_adapter_runs() {
    for (model, effort) in [
        ("gpt-5", "high"),
        ("gpt-6-luna-extra", "high"),
        ("luna", "high"),
        ("", "high"),
        ("gpt-6.1-sol", "ultra"),
        ("gpt-6.1-terra", "none"),
        ("gpt-6-astra", ""),
        ("GPT-6-LUNA", "high"),
    ] {
        let config = Config {
            mode: Mode::Luna,
            // A nonexistent executable proves validation happens before any process starts.
            command: vec!["crewdesk-nonexistent-controller-fixture".into()],
            timeout_ms: 30_000,
            controller_model: model.to_owned(),
            controller_effort: effort.to_owned(),
        };
        let error = format!(
            "{:#}",
            decide(&config, Kind::Route, route_input(), Path::new(".")).unwrap_err()
        );
        assert!(
            error.contains("controller_"),
            "{model}/{effort} must be rejected by the selection boundary: {error}"
        );
        assert!(
            !error.contains("nonexistent"),
            "{model}/{effort} must fail before the adapter is launched: {error}"
        );
        assert!(validate(&config).is_err(), "{model}/{effort}");
        // In auto mode the same selection must fail loudly rather than fall back silently.
        let auto = Config {
            mode: Mode::Auto,
            ..config.clone()
        };
        assert!(
            decide(&auto, Kind::Route, route_input(), Path::new(".")).is_err(),
            "{model}/{effort} must not fall back to local rules"
        );
    }
}

#[test]
fn an_adapter_that_reports_a_different_controller_is_rejected() {
    // Configured sol/high, adapter claims terra/high: the boundary compares against the
    // configuration rather than a hard-coded constant.
    let mut response = local(Kind::Route, route_input());
    response.source = "luna".into();
    response.calls = 1;
    response.controller_model = Some("gpt-6.1-terra".into());
    response.controller_effort = Some("high".into());
    let response = serde_json::to_string(&response).unwrap();
    #[cfg(windows)]
    let command = fixture(&format!(
        "[Console]::Out.Write('{}')",
        response.replace('\'', "''")
    ));
    #[cfg(not(windows))]
    let command = fixture(&format!(
        "printf '%s' '{}'",
        response.replace('\'', "'\\''")
    ));
    let error = format!(
        "{:#}",
        decide(
            &Config {
                mode: Mode::Luna,
                command,
                timeout_ms: 30_000,
                controller_model: "gpt-6.1-sol".into(),
                controller_effort: "high".into(),
            },
            Kind::Route,
            route_input(),
            Path::new("."),
        )
        .unwrap_err()
    );
    assert!(
        error.contains("unexpected control model"),
        "a mismatched controller must be rejected: {error}"
    );
}

#[test]
fn controller_effort_stays_independent_of_the_worker_effort() {
    // A low worker effort with a max controller effort must both survive unchanged.
    let input = json!({"task":"debug", "models":[{"id":"z-cheapest","efforts":["low"]}]});
    let mut response = local(Kind::Route, input.clone());
    response.source = "luna".into();
    response.calls = 1;
    response.controller_model = Some("gpt-6-astra".into());
    response.controller_effort = Some("max".into());
    let response = serde_json::to_string(&response).unwrap();
    #[cfg(windows)]
    let command = fixture(&format!(
        "[Console]::Out.Write('{}')",
        response.replace('\'', "''")
    ));
    #[cfg(not(windows))]
    let command = fixture(&format!(
        "printf '%s' '{}'",
        response.replace('\'', "'\\''")
    ));
    let decision = decide(
        &Config {
            mode: Mode::Luna,
            command,
            timeout_ms: 30_000,
            controller_model: "gpt-6-astra".into(),
            controller_effort: "max".into(),
        },
        Kind::Route,
        input,
        Path::new("."),
    )
    .unwrap();
    assert_eq!(decision.result["effort"], "low", "worker effort");
    assert_eq!(decision.controller_effort.as_deref(), Some("max"));
}
