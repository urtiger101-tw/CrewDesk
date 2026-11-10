# Baseline hermetic failures (59bbe19, no CREWDESK_* vars, private USERNAME and home)

Run with `-Mode test -Hermetic`. Failing tests:

- api::pane::submit::tests::write_failures_report_ambiguous_delivery_and_never_retry
- api::pane::submit::tests::daemon_rejects_out_of_range_before_paste
- api::pane::submit::tests::closing_pane_after_paste_cancels_enter_without_holding_lock
- api::pane::submit::tests::bracketed_composer_clear_and_swallowed_enter
- api::pane::submit::tests::bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted
- automation::decision::controller_tests::an_adapter_that_reports_a_different_controller_is_rejected
- automation::decision::controller_tests::the_default_selection_stays_luna_at_high_and_a_legacy_adapter_may_omit_it
- api::pane::submit::tests::plain_shell_fallback_delivers_without_bracketed_mode
- automation::decision::tests::external_success_consumes_the_envelope_and_unknown_model_falls_back
- api::pane::layout::tests::creation_commands_reach_new_panes_on_server_paths
- automation::decision::tests::controller_provenance_is_optional_and_separate_from_worker_effort
- automation::decision::controller_tests::controller_effort_stays_independent_of_the_worker_effort
- automation::decision::controller_tests::every_documented_controller_selection_travels_to_the_adapter_and_back
- automation::orchestrator::planner::controller_tests::a_nondefault_controller_selection_cannot_be_silently_omitted_by_propose
- automation::orchestrator::planner::controller_tests::propose_reports_the_selected_controller_in_its_request_and_receipt
- automation::orchestrator::planner::tests::a_controller_proposal_becomes_a_validated_multi_task_plan
- automation::orchestrator::planner::tests::max_tasks_is_clamped_and_out_must_differ_from_state_file
- automation::orchestrator::tests::inter_agent_message_propagation_and_dependency_injection
- automation::orchestrator::tests::dag_is_executed_and_finished_work_is_not_replayed
- automation::process::tests::argv_and_stdin_are_forwarded_without_shell_interpolation
- automation::orchestrator::tests::active_worker_cancellation_drains_in_flight_tasks_and_resumes_without_replay
- automation::process::tests::slow_adapter_is_stopped
- automation::orchestrator::tests::priority_decides_which_task_gets_a_limited_budget
- automation::router::tests::external_router_cannot_select_an_unknown_model
- automation::router::tests::external_router_receives_request_and_estimates_only_known_selection
- brand::tests::child_boundary_reinstalls_guard_after_environment_clear_and_overrides
- automation::router::tests::luna_controller_provenance_is_persisted_apart_from_worker_effort
- automation::orchestrator::tests::message_ledger_records_actual_assigned_recipient_under_agent_contention
- automation::orchestrator::tests::parallel_limit_and_conflicting_scopes_are_enforced_during_real_execution
- clipboard::tests::dibv5_decodes_to_png_with_correct_pixels_and_orientation
- automation::workflow::tests::cli_uses_configured_adapter_and_refuses_concurrent_advance
- clipboard::tests::windows_decoder_saves_to_canonical_brand_clipboard_path
- automation::orchestrator::tests::actual_usage_overrun_stops_later_dispatch
- automation::orchestrator::tests::luna_missing_adapter_keeps_tasks_running_with_persisted_effort_and_no_replay
- automation::router::tests::external_router_requires_only_a_json_model_object_and_successful_status
- desktop_acme::controller::tests::compose_review_start_and_finish_with_local_rules_and_a_synthetic_agent
- metadata::display::tests::profile_title_suffix_and_template_keep_none_unchanged
- metadata::display::tests::additive_state_and_identity_metadata_preserve_canonical_authority
- pane_utf8::tests::missing_shell_is_rejected_before_bootstrap
- pane_utf8::tests::shell_resolution_uses_pane_cwd_and_path
- plugins::process::guard_boundary_tests::capture_reinstalls_guard_after_env_clear_and_user_overrides
- render::aurora::tests::footer_focus_badge_and_restored_shell_use_live_pane_evidence

First panic lines per test:

```text
---- api::pane::submit::tests::write_failures_report_ambiguous_delivery_and_never_retry stdout ----

thread 'api::pane::submit::tests::write_failures_report_ambiguous_delivery_and_never_retry' (16312) panicked at src\api\pane\submit.rs:888:68:
--
---- api::pane::submit::tests::daemon_rejects_out_of_range_before_paste stdout ----

thread 'api::pane::submit::tests::daemon_rejects_out_of_range_before_paste' (41036) panicked at src\api\pane\submit.rs:888:68:
--
---- api::pane::submit::tests::closing_pane_after_paste_cancels_enter_without_holding_lock stdout ----

thread 'api::pane::submit::tests::closing_pane_after_paste_cancels_enter_without_holding_lock' (49768) panicked at src\api\pane\submit.rs:888:68:
--
---- api::pane::submit::tests::bracketed_composer_clear_and_swallowed_enter stdout ----

thread 'api::pane::submit::tests::bracketed_composer_clear_and_swallowed_enter' (35720) panicked at src\api\pane\submit.rs:888:68:
--
---- api::pane::submit::tests::bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted stdout ----

thread 'api::pane::submit::tests::bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted' (37584) panicked at src\api\pane\submit.rs:888:68:
--
---- automation::decision::controller_tests::an_adapter_that_reports_a_different_controller_is_rejected stdout ----

thread 'automation::decision::controller_tests::an_adapter_that_reports_a_different_controller_is_rejected' (23140) panicked at src\automation\decision\controller_tests.rs:235:5:
--
---- automation::decision::controller_tests::the_default_selection_stays_luna_at_high_and_a_legacy_adapter_may_omit_it stdout ----

thread 'automation::decision::controller_tests::the_default_selection_stays_luna_at_high_and_a_legacy_adapter_may_omit_it' (42372) panicked at src\automation\decision\controller_tests.rs:131:6:
--
---- api::pane::submit::tests::plain_shell_fallback_delivers_without_bracketed_mode stdout ----

thread 'api::pane::submit::tests::plain_shell_fallback_delivers_without_bracketed_mode' (37664) panicked at src\api\pane\submit.rs:1087:69:
--
---- automation::decision::tests::external_success_consumes_the_envelope_and_unknown_model_falls_back stdout ----

thread 'automation::decision::tests::external_success_consumes_the_envelope_and_unknown_model_falls_back' (45728) panicked at src\automation\decision\tests.rs:232:5:
--
---- api::pane::layout::tests::creation_commands_reach_new_panes_on_server_paths stdout ----

thread 'api::pane::layout::tests::creation_commands_reach_new_panes_on_server_paths' (30392) panicked at src\api\pane\layout.rs:332:10:
--
---- automation::decision::tests::controller_provenance_is_optional_and_separate_from_worker_effort stdout ----

thread 'automation::decision::tests::controller_provenance_is_optional_and_separate_from_worker_effort' (29072) panicked at src\automation\decision\tests.rs:348:6:
--
---- automation::decision::controller_tests::controller_effort_stays_independent_of_the_worker_effort stdout ----

thread 'automation::decision::controller_tests::controller_effort_stays_independent_of_the_worker_effort' (41084) panicked at src\automation\decision\controller_tests.rs:273:6:
--
---- automation::decision::controller_tests::every_documented_controller_selection_travels_to_the_adapter_and_back stdout ----

thread 'automation::decision::controller_tests::every_documented_controller_selection_travels_to_the_adapter_and_back' (16792) panicked at src\automation\decision\controller_tests.rs:95:37:
--
---- automation::orchestrator::planner::controller_tests::a_nondefault_controller_selection_cannot_be_silently_omitted_by_propose stdout ----

thread 'automation::orchestrator::planner::controller_tests::a_nondefault_controller_selection_cannot_be_silently_omitted_by_propose' (22452) panicked at src\automation\orchestrator\planner\controller_tests.rs:150:5:
--
---- automation::orchestrator::planner::controller_tests::propose_reports_the_selected_controller_in_its_request_and_receipt stdout ----

thread 'automation::orchestrator::planner::controller_tests::propose_reports_the_selected_controller_in_its_request_and_receipt' (39712) panicked at src\automation\orchestrator\planner\controller_tests.rs:131:37:
--
---- automation::orchestrator::planner::tests::a_controller_proposal_becomes_a_validated_multi_task_plan stdout ----

thread 'automation::orchestrator::planner::tests::a_controller_proposal_becomes_a_validated_multi_task_plan' (36836) panicked at src\automation\orchestrator\planner\tests.rs:191:66:
--
---- automation::orchestrator::planner::tests::max_tasks_is_clamped_and_out_must_differ_from_state_file stdout ----

thread 'automation::orchestrator::planner::tests::max_tasks_is_clamped_and_out_must_differ_from_state_file' (47664) panicked at src\automation\orchestrator\planner\tests.rs:485:57:
--
---- automation::orchestrator::tests::inter_agent_message_propagation_and_dependency_injection stdout ----

thread 'automation::orchestrator::tests::inter_agent_message_propagation_and_dependency_injection' (28132) panicked at src\automation\orchestrator\tests.rs:417:5:
--
---- automation::orchestrator::tests::dag_is_executed_and_finished_work_is_not_replayed stdout ----

thread 'automation::orchestrator::tests::dag_is_executed_and_finished_work_is_not_replayed' (44504) panicked at src\automation\orchestrator\tests.rs:179:5:
--
---- automation::process::tests::argv_and_stdin_are_forwarded_without_shell_interpolation stdout ----

thread 'automation::process::tests::argv_and_stdin_are_forwarded_without_shell_interpolation' (35812) panicked at src\automation\process.rs:169:10:
--
---- automation::orchestrator::tests::active_worker_cancellation_drains_in_flight_tasks_and_resumes_without_replay stdout ----

thread 'automation::orchestrator::tests::active_worker_cancellation_drains_in_flight_tasks_and_resumes_without_replay' (48992) panicked at src\automation\orchestrator\tests.rs:582:5:
--
---- automation::process::tests::slow_adapter_is_stopped stdout ----

thread 'automation::process::tests::slow_adapter_is_stopped' (29876) panicked at src\automation\process.rs:182:9:
--
---- automation::orchestrator::tests::priority_decides_which_task_gets_a_limited_budget stdout ----

thread 'automation::orchestrator::tests::priority_decides_which_task_gets_a_limited_budget' (43764) panicked at src\automation\orchestrator\tests.rs:292:5:
--
---- automation::router::tests::external_router_cannot_select_an_unknown_model stdout ----

thread 'automation::router::tests::external_router_cannot_select_an_unknown_model' (43036) panicked at src\automation\router.rs:436:9:
--
---- automation::router::tests::external_router_receives_request_and_estimates_only_known_selection stdout ----

thread 'automation::router::tests::external_router_receives_request_and_estimates_only_known_selection' (41864) panicked at src\automation\router.rs:418:53:
--
---- brand::tests::child_boundary_reinstalls_guard_after_environment_clear_and_overrides stdout ----

thread 'brand::tests::child_boundary_reinstalls_guard_after_environment_clear_and_overrides' (48212) panicked at src\brand.rs:526:39:
--
---- automation::router::tests::luna_controller_provenance_is_persisted_apart_from_worker_effort stdout ----

thread 'automation::router::tests::luna_controller_provenance_is_persisted_apart_from_worker_effort' (30680) panicked at src\automation\router.rs:526:87:
--
---- automation::orchestrator::tests::message_ledger_records_actual_assigned_recipient_under_agent_contention stdout ----

thread 'automation::orchestrator::tests::message_ledger_records_actual_assigned_recipient_under_agent_contention' (7444) panicked at src\automation\orchestrator\tests.rs:490:5:
--
---- automation::orchestrator::tests::parallel_limit_and_conflicting_scopes_are_enforced_during_real_execution stdout ----

thread 'automation::orchestrator::tests::parallel_limit_and_conflicting_scopes_are_enforced_during_real_execution' (40084) panicked at src\automation\orchestrator\tests.rs:362:5:
--
---- clipboard::tests::dibv5_decodes_to_png_with_correct_pixels_and_orientation stdout ----

thread 'clipboard::tests::dibv5_decodes_to_png_with_correct_pixels_and_orientation' (44812) panicked at src\clipboard.rs:476:62:
--
---- automation::workflow::tests::cli_uses_configured_adapter_and_refuses_concurrent_advance stdout ----
PR: None; head: None; status: not started; recovery: None
Next: advance to refresh GitHub evidence; --execute permits PR creation and reviewer requests; --allow-ci additionally permits configured CI dispatch.
--
---- clipboard::tests::windows_decoder_saves_to_canonical_brand_clipboard_path stdout ----

thread 'clipboard::tests::windows_decoder_saves_to_canonical_brand_clipboard_path' (47004) panicked at src\clipboard.rs:520:58:
--
---- automation::orchestrator::tests::actual_usage_overrun_stops_later_dispatch stdout ----

thread 'automation::orchestrator::tests::actual_usage_overrun_stops_later_dispatch' (45556) panicked at src\automation\orchestrator\tests.rs:134:5:
--
---- automation::orchestrator::tests::luna_missing_adapter_keeps_tasks_running_with_persisted_effort_and_no_replay stdout ----

thread 'automation::orchestrator::tests::luna_missing_adapter_keeps_tasks_running_with_persisted_effort_and_no_replay' (33500) panicked at src\automation\orchestrator\tests.rs:313:5:
--
---- automation::router::tests::external_router_requires_only_a_json_model_object_and_successful_status stdout ----

thread 'automation::router::tests::external_router_requires_only_a_json_model_object_and_successful_status' (50148) panicked at src\automation\router.rs:452:9:
--
---- desktop_acme::controller::tests::compose_review_start_and_finish_with_local_rules_and_a_synthetic_agent stdout ----

thread 'desktop_acme::controller::tests::compose_review_start_and_finish_with_local_rules_and_a_synthetic_agent' (29568) panicked at src\desktop_acme\controller_tests.rs:566:5:
--
---- metadata::display::tests::profile_title_suffix_and_template_keep_none_unchanged stdout ----

thread 'metadata::display::tests::profile_title_suffix_and_template_keep_none_unchanged' (48416) panicked at src\metadata\display.rs:449:14:
--
---- metadata::display::tests::additive_state_and_identity_metadata_preserve_canonical_authority stdout ----

thread 'metadata::display::tests::additive_state_and_identity_metadata_preserve_canonical_authority' (21320) panicked at src\metadata\display.rs:496:14:
--
---- pane_utf8::tests::missing_shell_is_rejected_before_bootstrap stdout ----

thread 'pane_utf8::tests::missing_shell_is_rejected_before_bootstrap' (34892) panicked at src\pane_utf8.rs:107:9:
--
---- pane_utf8::tests::shell_resolution_uses_pane_cwd_and_path stdout ----

thread 'pane_utf8::tests::shell_resolution_uses_pane_cwd_and_path' (46028) panicked at src\pane_utf8.rs:124:60:
--
---- plugins::process::guard_boundary_tests::capture_reinstalls_guard_after_env_clear_and_user_overrides stdout ----

thread 'plugins::process::guard_boundary_tests::capture_reinstalls_guard_after_env_clear_and_user_overrides' (49832) panicked at src\plugins\process.rs:290:71:
--
---- render::aurora::tests::footer_focus_badge_and_restored_shell_use_live_pane_evidence stdout ----

thread 'render::aurora::tests::footer_focus_badge_and_restored_shell_use_live_pane_evidence' (45404) panicked at src\render\aurora\tests.rs:176:10:
```
