//! JS bindings for `src/shared/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use napi_derive::napi;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;
pub mod utf16;

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

#[allow(dead_code)]
fn run<T>(f: impl FnOnce() -> Result<T, String>) -> napi::Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result.map_err(napi::Error::from_reason),
        Err(payload) => Err(napi::Error::from_reason(format!(
            "Rust panic: {}",
            panic_message(&*payload)
        ))),
    }
}

/// `agentBranchFor`.
#[napi(js_name = "agentBranchFor")]
pub fn agent_branch_for(wt_path: String) -> napi::Result<String> {
    run(move || {
        let out = port::agent_branch_for(wt_path)?;
        Ok(out)
    })
}

/// `isAgentProvider`.
#[napi(js_name = "isAgentProvider")]
pub fn is_agent_provider(value: String) -> napi::Result<bool> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::is_agent_provider(value)?;
        Ok(out)
    })
}

/// `normalizeAgentProvider`.
#[napi(js_name = "normalizeAgentProvider")]
pub fn normalize_agent_provider(
    value: String,
) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::normalize_agent_provider(value)?;
        Ok(out.map_or(
            napi::bindgen_prelude::Either::B(()),
            napi::bindgen_prelude::Either::A,
        ))
    })
}

/// `providerPreset`.
#[napi(js_name = "providerPreset")]
pub fn provider_preset(provider: String) -> napi::Result<String> {
    run(move || {
        let out = port::provider_preset(provider)?;
        crate::js::to_json(&out)
    })
}

/// `isClaudeProvider`.
#[napi(js_name = "isClaudeProvider")]
pub fn is_claude_provider(provider: Option<String>) -> napi::Result<bool> {
    run(move || {
        let out = port::is_claude_provider(provider)?;
        Ok(out)
    })
}

/// `isHiveAwareProvider`.
#[napi(js_name = "isHiveAwareProvider")]
pub fn is_hive_aware_provider(provider: Option<String>) -> napi::Result<bool> {
    run(move || {
        let out = port::is_hive_aware_provider(provider)?;
        Ok(out)
    })
}

/// `canReceiveInbox`.
#[napi(js_name = "canReceiveInbox")]
pub fn can_receive_inbox(provider: Option<String>) -> napi::Result<bool> {
    run(move || {
        let out = port::can_receive_inbox(provider)?;
        Ok(out)
    })
}

/// `inferAgentProvider`.
#[napi(js_name = "inferAgentProvider")]
pub fn infer_agent_provider(command: Option<String>, explicit: String) -> napi::Result<String> {
    run(move || {
        let explicit = crate::js::from_json(&explicit)?;
        let out = port::infer_agent_provider(command, explicit)?;
        Ok(out)
    })
}

/// `bridgeOf`.
#[napi(js_name = "bridgeOf")]
pub fn bridge_of(provider: Option<String>) -> napi::Result<String> {
    run(move || {
        let out = port::bridge_of(provider)?;
        crate::js::to_json(&out)
    })
}

/// `defaultCommandForProvider`.
#[napi(js_name = "defaultCommandForProvider")]
pub fn default_command_for_provider(
    provider: String,
    fallback: Option<String>,
) -> napi::Result<String> {
    run(move || {
        let out = port::default_command_for_provider(provider, fallback)?;
        Ok(out)
    })
}

/// `autoModeFlagForProvider`.
#[napi(js_name = "autoModeFlagForProvider")]
pub fn auto_mode_flag_for_provider(provider: String) -> napi::Result<String> {
    run(move || {
        let out = port::auto_mode_flag_for_provider(provider)?;
        Ok(out)
    })
}

/// `argsWithAutoModeFlag`.
#[napi(js_name = "argsWithAutoModeFlag")]
pub fn args_with_auto_mode_flag(
    args: Vec<String>,
    auto_mode: bool,
    provider: String,
) -> napi::Result<Vec<String>> {
    run(move || {
        let out = port::args_with_auto_mode_flag(args, auto_mode, provider)?;
        Ok(out)
    })
}

/// `hasAutoModeStance`.
#[napi(js_name = "hasAutoModeStance")]
pub fn has_auto_mode_stance(args: Vec<String>, provider: String) -> napi::Result<bool> {
    run(move || {
        let out = port::has_auto_mode_stance(args, provider)?;
        Ok(out)
    })
}

/// `nonInteractiveEnvForProvider`.
#[napi(js_name = "nonInteractiveEnvForProvider")]
pub fn non_interactive_env_for_provider(provider: String) -> napi::Result<String> {
    run(move || {
        let out = port::non_interactive_env_for_provider(provider)?;
        crate::js::to_json(&out)
    })
}

/// `commandGroupsForProvider`.
#[napi(js_name = "commandGroupsForProvider")]
pub fn command_groups_for_provider(provider: String) -> napi::Result<String> {
    run(move || {
        let out = port::command_groups_for_provider(provider)?;
        crate::js::to_json(&out)
    })
}

/// `installInfoForProvider`.
#[napi(js_name = "installInfoForProvider")]
pub fn install_info_for_provider(
    provider: String,
    platform: Option<String>,
) -> napi::Result<String> {
    run(move || {
        let out = port::install_info_for_provider(provider, platform)?;
        crate::js::to_json(&out)
    })
}

/// `isDurableRole`.
#[napi(js_name = "isDurableRole")]
pub fn is_durable_role(text: Option<String>) -> napi::Result<bool> {
    run(move || {
        let out = port::is_durable_role(text)?;
        Ok(out)
    })
}

/// `preferredAgentRole`.
#[napi(js_name = "preferredAgentRole")]
pub fn preferred_agent_role(
    candidate: Option<String>,
    fallback: Option<String>,
    is_god: Option<bool>,
) -> napi::Result<String> {
    run(move || {
        let out = port::preferred_agent_role(candidate, fallback, is_god)?;
        Ok(out)
    })
}

/// `roleForHiveSpawn`.
#[napi(js_name = "roleForHiveSpawn")]
pub fn role_for_hive_spawn(
    agent: String,
) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
    run(move || {
        let agent = crate::js::from_json(&agent)?;
        let out = port::role_for_hive_spawn(agent)?;
        Ok(out.map_or(
            napi::bindgen_prelude::Either::B(()),
            napi::bindgen_prelude::Either::A,
        ))
    })
}

/// `selectBroadcastTargets`.
#[napi(js_name = "selectBroadcastTargets")]
pub fn select_broadcast_targets(agents: String, from_id: String) -> napi::Result<Vec<String>> {
    run(move || {
        let agents = crate::js::from_json(&agents)?;
        let out = port::select_broadcast_targets(agents, from_id)?;
        Ok(out)
    })
}

/// `codexRemoteAliasPath`.
#[napi(js_name = "codexRemoteAliasPath")]
pub fn codex_remote_alias_path(
    real_home: String,
    agent_id: String,
    temp_root: Option<String>,
) -> napi::Result<String> {
    run(move || {
        let out = port::codex_remote_alias_path(real_home, agent_id, temp_root)?;
        Ok(out)
    })
}

/// `codexRemoteSocketFits`.
#[napi(js_name = "codexRemoteSocketFits")]
pub fn codex_remote_socket_fits(short_home: String) -> napi::Result<bool> {
    run(move || {
        let out = port::codex_remote_socket_fits(short_home)?;
        Ok(out)
    })
}

/// `codexRemoteEndpoint`.
#[napi(js_name = "codexRemoteEndpoint")]
pub fn codex_remote_endpoint(short_home: String) -> napi::Result<String> {
    run(move || {
        let out = port::codex_remote_endpoint(short_home)?;
        Ok(out)
    })
}

/// `withCodexRemoteArgs`.
#[napi(js_name = "withCodexRemoteArgs")]
pub fn with_codex_remote_args(args: Vec<String>, endpoint: String) -> napi::Result<Vec<String>> {
    run(move || {
        let out = port::with_codex_remote_args(args, endpoint)?;
        Ok(out)
    })
}

/// `tokenizeCommand`.
#[napi(js_name = "tokenizeCommand")]
pub fn tokenize_command(command: String) -> napi::Result<Vec<String>> {
    run(move || {
        let out = port::tokenize_command(command)?;
        Ok(out)
    })
}

/// `planOpFor`.
#[napi(js_name = "planOpFor")]
pub fn plan_op_for(name: String, input: String) -> napi::Result<String> {
    run(move || {
        let input = crate::js::from_json(&input)?;
        let out = port::plan_op_for(name, input)?;
        crate::js::to_json(&out)
    })
}

/// `derivePlan`.
#[napi(js_name = "derivePlan")]
pub fn derive_plan(entries: String) -> napi::Result<String> {
    run(move || {
        let entries = crate::js::from_json(&entries)?;
        let out = port::derive_plan(entries)?;
        crate::js::to_json(&out)
    })
}

/// `summarizeToolInput`.
#[napi(js_name = "summarizeToolInput")]
pub fn summarize_tool_input(name: String, input: String) -> napi::Result<String> {
    run(move || {
        let input = crate::js::from_json(&input)?;
        let out = port::summarize_tool_input(name, input)?;
        Ok(out)
    })
}

/// `toolTargets`.
#[napi(js_name = "toolTargets")]
pub fn tool_targets(name: String, input: String) -> napi::Result<Vec<String>> {
    run(move || {
        let input = crate::js::from_json(&input)?;
        let out = port::tool_targets(name, input)?;
        Ok(out)
    })
}

/// `cleanUserText`.
#[napi(js_name = "cleanUserText")]
pub fn clean_user_text(raw: String) -> napi::Result<String> {
    run(move || {
        let out = port::clean_user_text(raw)?;
        Ok(out)
    })
}

/// `parseTranscriptRecord`.
#[napi(js_name = "parseTranscriptRecord")]
pub fn parse_transcript_record(rec: String) -> napi::Result<String> {
    run(move || {
        let rec = crate::js::from_json(&rec)?;
        let out = port::parse_transcript_record(rec)?;
        crate::js::to_json(&out)
    })
}

/// `parseTranscriptChunk`.
#[napi(js_name = "parseTranscriptChunk")]
pub fn parse_transcript_chunk(text: String) -> napi::Result<String> {
    run(move || {
        let out = port::parse_transcript_chunk(text)?;
        crate::js::to_json(&out)
    })
}

/// `foldConversation`.
#[napi(js_name = "foldConversation")]
pub fn fold_conversation(prev: String, items: String) -> napi::Result<String> {
    run(move || {
        let prev = crate::js::from_json(&prev)?;
        let items = crate::js::from_json(&items)?;
        let out = port::fold_conversation(prev, items)?;
        crate::js::to_json(&out)
    })
}

/// `findAgentMentions`.
#[napi(js_name = "findAgentMentions")]
pub fn find_agent_mentions(
    text: String,
    agents: String,
    self_id: Option<String>,
) -> napi::Result<String> {
    run(move || {
        let agents = crate::js::from_json(&agents)?;
        let out = port::find_agent_mentions(text, agents, self_id)?;
        crate::js::to_json(&out)
    })
}

/// `isEffortLevel`.
#[napi(js_name = "isEffortLevel")]
pub fn is_effort_level(v: String) -> napi::Result<bool> {
    run(move || {
        let v = crate::js::from_json(&v)?;
        let out = port::is_effort_level(v)?;
        Ok(out)
    })
}

/// `effortLevelsFor`.
#[napi(js_name = "effortLevelsFor")]
pub fn effort_levels_for(provider: Option<String>) -> napi::Result<String> {
    run(move || {
        let out = port::effort_levels_for(provider)?;
        crate::js::to_json(&out)
    })
}

/// `effortFor`.
#[napi(js_name = "effortFor")]
pub fn effort_for(provider: Option<String>, effort: String) -> napi::Result<String> {
    run(move || {
        let effort = crate::js::from_json(&effort)?;
        let out = port::effort_for(provider, effort)?;
        crate::js::to_json(&out)
    })
}

/// `effortArg`.
#[napi(js_name = "effortArg")]
pub fn effort_arg(provider: Option<String>, effort: String) -> napi::Result<String> {
    run(move || {
        let effort = crate::js::from_json(&effort)?;
        let out = port::effort_arg(provider, effort)?;
        Ok(out)
    })
}

/// `classifyEngineAvailability`.
#[napi(js_name = "classifyEngineAvailability")]
pub fn classify_engine_availability(statuses: String, provider: String) -> napi::Result<String> {
    run(move || {
        let statuses = crate::js::from_json(&statuses)?;
        let out = port::classify_engine_availability(statuses, provider)?;
        crate::js::to_json(&out)
    })
}

/// `engineBlocksOnboarding`.
#[napi(js_name = "engineBlocksOnboarding")]
pub fn engine_blocks_onboarding(a: String) -> napi::Result<bool> {
    run(move || {
        let a = crate::js::from_json(&a)?;
        let out = port::engine_blocks_onboarding(a)?;
        Ok(out)
    })
}

/// `engineAvailabilityBadge`.
#[napi(js_name = "engineAvailabilityBadge")]
pub fn engine_availability_badge(a: String) -> napi::Result<Option<String>> {
    run(move || {
        let a = crate::js::from_json(&a)?;
        let out = port::engine_availability_badge(a)?;
        Ok(out)
    })
}

/// `engineAvailabilityMessage`.
#[napi(js_name = "engineAvailabilityMessage")]
pub fn engine_availability_message(a: String, label: String) -> napi::Result<Option<String>> {
    run(move || {
        let a = crate::js::from_json(&a)?;
        let out = port::engine_availability_message(a, label)?;
        Ok(out)
    })
}

/// `formatBytes`.
#[napi(js_name = "formatBytes")]
pub fn format_bytes(n: f64) -> napi::Result<String> {
    run(move || {
        let out = port::format_bytes(n)?;
        Ok(out)
    })
}

/// `resolveGodName`.
#[napi(js_name = "resolveGodName")]
pub fn resolve_god_name(persisted_name: Option<String>) -> napi::Result<String> {
    run(move || {
        let out = port::resolve_god_name(persisted_name)?;
        Ok(out)
    })
}

/// `isSafeRelPath`.
#[napi(js_name = "isSafeRelPath")]
pub fn is_safe_rel_path(p: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_safe_rel_path(p)?;
        Ok(out)
    })
}

/// `validateHireManifest`.
#[napi(js_name = "validateHireManifest")]
pub fn validate_hire_manifest(raw: String) -> napi::Result<String> {
    run(move || {
        let raw = crate::js::from_json(&raw)?;
        let out = port::validate_hire_manifest(raw)?;
        crate::js::to_json(&out)
    })
}

/// `enqueueHires`.
#[napi(js_name = "enqueueHires")]
pub fn enqueue_hires(queue: String, incoming: String) -> napi::Result<String> {
    run(move || {
        let queue = crate::js::from_json(&queue)?;
        let incoming = crate::js::from_json(&incoming)?;
        let out = port::enqueue_hires(queue, incoming)?;
        crate::js::to_json(&out)
    })
}

/// `finishCurrentHire`.
#[napi(js_name = "finishCurrentHire")]
pub fn finish_current_hire(queue: String) -> napi::Result<String> {
    run(move || {
        let queue = crate::js::from_json(&queue)?;
        let out = port::finish_current_hire(queue)?;
        crate::js::to_json(&out)
    })
}

/// `clearHireQueue`.
#[napi(js_name = "clearHireQueue")]
pub fn clear_hire_queue(_queue: String) -> napi::Result<String> {
    run(move || {
        let _queue = crate::js::from_json(&_queue)?;
        let out = port::clear_hire_queue(_queue)?;
        crate::js::to_json(&out)
    })
}

/// `hireQueueProgress`.
#[napi(js_name = "hireQueueProgress")]
pub fn hire_queue_progress(queue: String) -> napi::Result<String> {
    run(move || {
        let queue = crate::js::from_json(&queue)?;
        let out = port::hire_queue_progress(queue)?;
        crate::js::to_json(&out)
    })
}

/// `inboxNudgeText`.
#[napi(js_name = "inboxNudgeText")]
pub fn inbox_nudge_text(ids: Vec<String>) -> napi::Result<String> {
    run(move || {
        let out = port::inbox_nudge_text(ids)?;
        Ok(out)
    })
}

/// `isInboxNudge`.
#[napi(js_name = "isInboxNudge")]
pub fn is_inbox_nudge(text: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_inbox_nudge(text)?;
        Ok(out)
    })
}

/// `parseInboxNudge`.
#[napi(js_name = "parseInboxNudge")]
pub fn parse_inbox_nudge(text: String) -> napi::Result<String> {
    run(move || {
        let out = port::parse_inbox_nudge(text)?;
        crate::js::to_json(&out)
    })
}

/// `validateHookEvent`.
#[napi(js_name = "validateHookEvent")]
pub fn validate_hook_event(value: String) -> napi::Result<bool> {
    run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::validate_hook_event(value)?;
        Ok(out)
    })
}

/// `extensionOf`.
#[napi(js_name = "extensionOf")]
pub fn extension_of(p: String) -> napi::Result<String> {
    run(move || {
        let out = port::extension_of(p)?;
        Ok(out)
    })
}

/// `imageMimeForPath`.
#[napi(js_name = "imageMimeForPath")]
pub fn image_mime_for_path(p: String) -> napi::Result<Option<String>> {
    run(move || {
        let out = port::image_mime_for_path(p)?;
        Ok(out)
    })
}

/// `isImagePath`.
#[napi(js_name = "isImagePath")]
pub fn is_image_path(p: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_image_path(p)?;
        Ok(out)
    })
}

/// `isSvgPath`.
#[napi(js_name = "isSvgPath")]
pub fn is_svg_path(p: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_svg_path(p)?;
        Ok(out)
    })
}

/// `formatImageBytes`.
#[napi(js_name = "formatImageBytes")]
pub fn format_image_bytes(n: f64) -> napi::Result<String> {
    run(move || {
        let out = port::format_image_bytes(n)?;
        Ok(out)
    })
}

/// `isComposingKey`.
#[napi(js_name = "isComposingKey")]
pub fn is_composing_key(e: String) -> napi::Result<bool> {
    run(move || {
        let e = crate::js::from_json(&e)?;
        let out = port::is_composing_key(e)?;
        Ok(out)
    })
}

/// `mcpCatalogEntry`.
#[napi(js_name = "mcpCatalogEntry")]
pub fn mcp_catalog_entry(id: String) -> napi::Result<String> {
    run(move || {
        let out = port::mcp_catalog_entry(id)?;
        crate::js::to_json(&out)
    })
}

/// `isSafeReadonlyMcp`.
#[napi(js_name = "isSafeReadonlyMcp")]
pub fn is_safe_readonly_mcp(id: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_safe_readonly_mcp(id)?;
        Ok(out)
    })
}

/// `defaultMcpDefaults`.
#[napi(js_name = "defaultMcpDefaults")]
pub fn default_mcp_defaults() -> napi::Result<String> {
    run(move || {
        let out = port::default_mcp_defaults()?;
        crate::js::to_json(&out)
    })
}

/// `parseModelCatalog`.
#[napi(js_name = "parseModelCatalog")]
pub fn parse_model_catalog(raw: String) -> napi::Result<String> {
    run(move || {
        let raw = crate::js::from_json(&raw)?;
        let out = port::parse_model_catalog(raw)?;
        crate::js::to_json(&out)
    })
}

/// `contextCommandsForProvider`.
#[napi(js_name = "contextCommandsForProvider")]
pub fn context_commands_for_provider(provider: String) -> napi::Result<String> {
    run(move || {
        let out = port::context_commands_for_provider(provider)?;
        crate::js::to_json(&out)
    })
}

/// `compactionCommandForProvider`.
#[napi(js_name = "compactionCommandForProvider")]
pub fn compaction_command_for_provider(
    provider: String,
    message: Option<String>,
) -> napi::Result<Option<String>> {
    run(move || {
        let out = port::compaction_command_for_provider(provider, message)?;
        Ok(out)
    })
}

/// `isCompactionCommand`.
#[napi(js_name = "isCompactionCommand")]
pub fn is_compaction_command(text: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_compaction_command(text)?;
        Ok(out)
    })
}

/// `clearCommandForProvider`.
#[napi(js_name = "clearCommandForProvider")]
pub fn clear_command_for_provider(
    provider: String,
    message: Option<String>,
) -> napi::Result<Option<String>> {
    run(move || {
        let out = port::clear_command_for_provider(provider, message)?;
        Ok(out)
    })
}

/// `remoteControlCommandForProvider`.
#[napi(js_name = "remoteControlCommandForProvider")]
pub fn remote_control_command_for_provider(
    provider: String,
    session_name: Option<String>,
) -> napi::Result<Option<String>> {
    run(move || {
        let out = port::remote_control_command_for_provider(provider, session_name)?;
        Ok(out)
    })
}

/// `terminalReadySettleMs`.
#[napi(js_name = "terminalReadySettleMs")]
pub fn terminal_ready_settle_ms(provider: String) -> napi::Result<f64> {
    run(move || {
        let out = port::terminal_ready_settle_ms(provider)?;
        Ok(out)
    })
}

/// `terminalReadyToReceive`.
#[napi(js_name = "terminalReadyToReceive")]
pub fn terminal_ready_to_receive(
    has_output: Option<bool>,
    elapsed_ms: f64,
    provider: String,
) -> napi::Result<bool> {
    run(move || {
        let out = port::terminal_ready_to_receive(has_output, elapsed_ms, provider)?;
        Ok(out)
    })
}

/// `ptyIdFor`.
#[napi(js_name = "ptyIdFor")]
pub fn pty_id_for(key: String, agent_id: String) -> napi::Result<String> {
    run(move || {
        let out = port::pty_id_for(key, agent_id)?;
        Ok(out)
    })
}

/// `isPtyIdOfHive`.
#[napi(js_name = "isPtyIdOfHive")]
pub fn is_pty_id_of_hive(id: String, key: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_pty_id_of_hive(id, key)?;
        Ok(out)
    })
}

/// `godPtyIdFor`.
#[napi(js_name = "godPtyIdFor")]
pub fn god_pty_id_for(key: String) -> napi::Result<String> {
    run(move || {
        let out = port::god_pty_id_for(key)?;
        Ok(out)
    })
}

/// `isGodPtyId`.
#[napi(js_name = "isGodPtyId")]
pub fn is_god_pty_id(id: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_god_pty_id(id)?;
        Ok(out)
    })
}

/// `parseVersion`.
#[napi(js_name = "parseVersion")]
pub fn parse_version(v: String) -> napi::Result<String> {
    run(move || {
        let out = port::parse_version(v)?;
        crate::js::to_json(&out)
    })
}

/// `isNewer`.
#[napi(js_name = "isNewer")]
pub fn is_newer(candidate: String, current: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_newer(candidate, current)?;
        Ok(out)
    })
}

/// `tabLabel`.
#[napi(js_name = "tabLabel")]
pub fn tab_label(repo_root: Option<String>) -> napi::Result<String> {
    run(move || {
        let out = port::tab_label(repo_root)?;
        Ok(out)
    })
}

/// `isOutside`.
#[napi(js_name = "isOutside")]
pub fn is_outside(p: String, b: String) -> napi::Result<bool> {
    run(move || {
        let p = crate::js::from_json(&p)?;
        let b = crate::js::from_json(&b)?;
        let out = port::is_outside(p, b)?;
        Ok(out)
    })
}

/// `mergeTaskLedger`.
#[napi(js_name = "mergeTaskLedger")]
pub fn merge_task_ledger(existing: String, incoming: String) -> napi::Result<String> {
    run(move || {
        let existing = crate::js::from_json(&existing)?;
        let incoming = crate::js::from_json(&incoming)?;
        let out = port::merge_task_ledger(existing, incoming)?;
        crate::js::to_json(&out)
    })
}

/// `patchTaskInLedger`.
#[napi(js_name = "patchTaskInLedger")]
pub fn patch_task_in_ledger(raw_tasks: String, id: String, patch: String) -> napi::Result<String> {
    run(move || {
        let raw_tasks = crate::js::from_json(&raw_tasks)?;
        let patch = crate::js::from_json(&patch)?;
        let out = port::patch_task_in_ledger(raw_tasks, id, patch)?;
        crate::js::to_json(&out)
    })
}

/// `buildTeamPrompt`.
#[napi(js_name = "buildTeamPrompt")]
pub fn build_team_prompt(input: String) -> napi::Result<String> {
    run(move || {
        let input = crate::js::from_json(&input)?;
        let out = port::build_team_prompt(input)?;
        Ok(out)
    })
}

/// `buildAgentDraftPrompt`.
#[napi(js_name = "buildAgentDraftPrompt")]
pub fn build_agent_draft_prompt(input: String) -> napi::Result<String> {
    run(move || {
        let input = crate::js::from_json(&input)?;
        let out = port::build_agent_draft_prompt(input)?;
        Ok(out)
    })
}

/// `parseTeamResponse`.
#[napi(js_name = "parseTeamResponse")]
pub fn parse_team_response(text: String) -> napi::Result<String> {
    run(move || {
        let out = port::parse_team_response(text)?;
        crate::js::to_json(&out)
    })
}

/// `detectTerminalMenu`.
#[napi(js_name = "detectTerminalMenu")]
pub fn detect_terminal_menu(screen: Vec<String>) -> napi::Result<String> {
    run(move || {
        let out = port::detect_terminal_menu(screen)?;
        crate::js::to_json(&out)
    })
}

/// `menuKeystrokes`.
#[napi(js_name = "menuKeystrokes")]
pub fn menu_keystrokes(menu: String, target: f64) -> napi::Result<Vec<String>> {
    run(move || {
        let menu = crate::js::from_json(&menu)?;
        let out = port::menu_keystrokes(menu, target)?;
        Ok(out)
    })
}

/// `stripUrlToken`.
#[napi(js_name = "stripUrlToken")]
pub fn strip_url_token(raw: String) -> napi::Result<String> {
    run(move || {
        let out = port::strip_url_token(raw)?;
        Ok(out)
    })
}

/// `terminalLinkSpans`.
#[napi(js_name = "terminalLinkSpans")]
pub fn terminal_link_spans(text: String) -> napi::Result<String> {
    run(move || {
        let out = port::terminal_link_spans(text)?;
        crate::js::to_json(&out)
    })
}

/// `stripPathToken`.
#[napi(js_name = "stripPathToken")]
pub fn strip_path_token(raw: String) -> napi::Result<String> {
    run(move || {
        let out = port::strip_path_token(raw)?;
        Ok(out)
    })
}

/// `isPathToken`.
#[napi(js_name = "isPathToken")]
pub fn is_path_token(token: String) -> napi::Result<bool> {
    run(move || {
        let out = port::is_path_token(token)?;
        Ok(out)
    })
}

/// `classifyPathToken`.
#[napi(js_name = "classifyPathToken")]
pub fn classify_path_token(token: String) -> napi::Result<String> {
    run(move || {
        let out = port::classify_path_token(token)?;
        Ok(out)
    })
}

/// `resolveTerminalTheme`.
#[napi(js_name = "resolveTerminalTheme")]
pub fn resolve_terminal_theme(configured: String) -> napi::Result<String> {
    run(move || {
        let configured = crate::js::from_json(&configured)?;
        let out = port::resolve_terminal_theme(configured)?;
        Ok(out)
    })
}

/// `toolCatalog`.
#[napi(js_name = "toolCatalog")]
pub fn tool_catalog() -> napi::Result<String> {
    run(move || {
        let out = port::tool_catalog()?;
        crate::js::to_json(&out)
    })
}

/// `setupPrompt`.
#[napi(js_name = "setupPrompt")]
pub fn setup_prompt(missing: String) -> napi::Result<String> {
    run(move || {
        let missing = crate::js::from_json(&missing)?;
        let out = port::setup_prompt(missing)?;
        Ok(out)
    })
}

/// `normalizeWeekly`.
#[napi(js_name = "normalizeWeekly")]
pub fn normalize_weekly(w: String) -> napi::Result<String> {
    run(move || {
        let w = crate::js::from_json(&w)?;
        let out = port::normalize_weekly(w)?;
        crate::js::to_json(&out)
    })
}

/// `formatMinute`.
#[napi(js_name = "formatMinute")]
pub fn format_minute(minute: f64) -> napi::Result<String> {
    run(move || {
        let out = port::format_minute(minute)?;
        Ok(out)
    })
}

/// `formatWeekly`.
#[napi(js_name = "formatWeekly")]
pub fn format_weekly(w: String) -> napi::Result<String> {
    run(move || {
        let w = crate::js::from_json(&w)?;
        let out = port::format_weekly(w)?;
        Ok(out)
    })
}

/// `nextWeeklyFireMs`.
#[napi(js_name = "nextWeeklyFireMs")]
pub fn next_weekly_fire_ms(w: String, now_ms: f64) -> napi::Result<Option<f64>> {
    run(move || {
        let w = crate::js::from_json(&w)?;
        let out = port::next_weekly_fire_ms(w, now_ms)?;
        Ok(out)
    })
}

/// `previousWeeklyFireMs`.
#[napi(js_name = "previousWeeklyFireMs")]
pub fn previous_weekly_fire_ms(w: String, now_ms: f64) -> napi::Result<Option<f64>> {
    run(move || {
        let w = crate::js::from_json(&w)?;
        let out = port::previous_weekly_fire_ms(w, now_ms)?;
        Ok(out)
    })
}

/// `weeklyDelayMs`.
#[napi(js_name = "weeklyDelayMs")]
pub fn weekly_delay_ms(
    w: String,
    now_ms: f64,
    last_fired_at: Option<f64>,
) -> napi::Result<Option<f64>> {
    run(move || {
        let w = crate::js::from_json(&w)?;
        let out = port::weekly_delay_ms(w, now_ms, last_fired_at)?;
        Ok(out)
    })
}

// ---- the binary wire ------------------------------------------------------------------------

type WireBuffers = (
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint32Array,
);

thread_local! {
    static WIRE: std::cell::RefCell<Option<WireBuffers>> = const { std::cell::RefCell::new(None) };
    static PENDING: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Registers the argument, result and argument-length buffers `index.cjs` uses.
#[napi(js_name = "rustAnythingWireInit")]
pub fn rust_anything_wire_init(
    input: napi::bindgen_prelude::Uint8Array,
    output: napi::bindgen_prelude::Uint8Array,
    len: napi::bindgen_prelude::Uint32Array,
) {
    WIRE.with(|w| *w.borrow_mut() = Some((input, output, len)));
}

/// Copies a result that did not fit into the (now larger) result buffer.
#[napi(js_name = "rustAnythingWireFlush")]
pub fn rust_anything_wire_flush() -> f64 {
    let bytes = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    WIRE.with(|w| {
        let mut w = w.borrow_mut();
        let Some((_, output, _)) = w.as_mut() else {
            return -1.0;
        };
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        n as f64
    })
}

/// Reads the argument bytes (`wLen[0]` of them), runs `f`, and writes its result; a negative
/// return is the size of a result that did not fit, kept for `rustAnythingWireFlush`.
fn wire_io(
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> napi::Result<f64> {
    WIRE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some((input, output, len)) = guard.as_mut() else {
            return Err(napi::Error::from_reason(
                "rust-anything: the wire buffers are not registered",
            ));
        };
        let len = (len.first().copied().unwrap_or(0) as usize).min(input.len());
        let mut w = wire::Writer(SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut())));
        w.0.clear();
        let result = run(|| f(&mut wire::Reader::new(&input[..len]), &mut w));
        let keep = |w: wire::Writer| SCRATCH.with(|s| *s.borrow_mut() = w.0);
        match result {
            // A result of another shape than the TS type: JS runs the call through JSON.
            Err(e) if e.reason.starts_with(wire::MISMATCH) => {
                keep(w);
                return Ok(f64::NAN);
            }
            Err(e) => {
                keep(w);
                let mut m = wire::Writer::default();
                m.string16(&e.reason);
                // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
                let out = unsafe { output.as_mut() };
                if m.0.len() > out.len() {
                    return Err(e);
                }
                out[..m.0.len()].copy_from_slice(&m.0);
                return Ok(f64::INFINITY);
            }
            Ok(()) => {}
        }
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = w.0.len();
        if n > out.len() {
            PENDING.with(|p| *p.borrow_mut() = w.0);
            return Ok(-(n as f64));
        }
        out[..n].copy_from_slice(&w.0);
        keep(w);
        Ok(n as f64)
    })
}

/// `agentBranchFor` over the binary wire.
#[napi(js_name = "agentBranchForWire")]
pub fn agent_branch_for_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let wt_path: String = r.string16()?;
        let out = &port::agent_branch_for(wt_path)?;
        w.string16(out);
        Ok(())
    })
}

static S_IS_AGENT_PROVIDER_0: wire::Schema = wire::Schema::Dyn;

/// `isAgentProvider` over the binary wire.
#[napi(js_name = "isAgentProviderWire")]
pub fn is_agent_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_IS_AGENT_PROVIDER_0)?;
        let out = &port::is_agent_provider(value)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_NORMALIZE_AGENT_PROVIDER_0: wire::Schema = wire::Schema::Dyn;

/// `normalizeAgentProvider` over the binary wire.
#[napi(js_name = "normalizeAgentProviderWire")]
pub fn normalize_agent_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_NORMALIZE_AGENT_PROVIDER_0)?;
        let out = &port::normalize_agent_provider(value)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_PROVIDER_PRESET_OUT: wire::Schema = wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("defaultCommand", wire::Schema::Str16),
    (
        "commandGroups",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("title", wire::Schema::Str16),
            ("items", wire::Schema::List(&wire::Schema::Dyn)),
        ])),
    ),
    (
        "nonInteractiveEnv",
        wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Str16)),
    ),
    ("autoModeFlag", wire::Schema::Str16),
    ("supportsModel", wire::Schema::Bool),
    ("modelFlag", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("autoFlag", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("hiveAware", wire::Schema::Bool),
    ("hookBridge", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "bridge",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("kind", wire::Schema::Str16),
            ("shim", wire::Schema::Str16),
        ])),
    ),
    (
        "recommendedOrchestratorModel",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
    ("canReceiveInbox", wire::Schema::Bool),
    (
        "initialPromptFlag",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
    ("seedDelivery", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "positionalInitialPrompt",
        wire::Schema::OptJs(&wire::Schema::Bool),
    ),
    ("resumeFlag", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("installCommand", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "nativeInstallCommand",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("posix", wire::Schema::Str16),
            ("win32", wire::Schema::Str16),
        ])),
    ),
    ("docsUrl", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "autoStanceTokens",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    (
        "resumeSubcommand",
        wire::Schema::OptJs(&wire::Schema::Str16),
    ),
]);

/// `providerPreset` over the binary wire.
#[napi(js_name = "providerPresetWire")]
pub fn provider_preset_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let out = &port::provider_preset(provider)?;
        wire::write_value(w, out, &S_PROVIDER_PRESET_OUT)?;
        Ok(())
    })
}

/// `isClaudeProvider` over the binary wire.
#[napi(js_name = "isClaudeProviderWire")]
pub fn is_claude_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::is_claude_provider(provider)?;
        w.bool(*out);
        Ok(())
    })
}

/// `isHiveAwareProvider` over the binary wire.
#[napi(js_name = "isHiveAwareProviderWire")]
pub fn is_hive_aware_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::is_hive_aware_provider(provider)?;
        w.bool(*out);
        Ok(())
    })
}

/// `canReceiveInbox` over the binary wire.
#[napi(js_name = "canReceiveInboxWire")]
pub fn can_receive_inbox_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::can_receive_inbox(provider)?;
        w.bool(*out);
        Ok(())
    })
}

/// `inferAgentProvider` over the binary wire.
#[napi(js_name = "inferAgentProviderWire")]
pub fn infer_agent_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let command: Option<String> = r.opt_js(|r| r.string16())?;
        let explicit: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::infer_agent_provider(command, explicit)?;
        w.string16(out);
        Ok(())
    })
}

static S_BRIDGE_OF_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("kind", wire::Schema::Str16),
    ("shim", wire::Schema::Str16),
]));

/// `bridgeOf` over the binary wire.
#[napi(js_name = "bridgeOfWire")]
pub fn bridge_of_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::bridge_of(provider)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_BRIDGE_OF_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

/// `defaultCommandForProvider` over the binary wire.
#[napi(js_name = "defaultCommandForProviderWire")]
pub fn default_command_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let fallback: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::default_command_for_provider(provider, fallback)?;
        w.string16(out);
        Ok(())
    })
}

/// `autoModeFlagForProvider` over the binary wire.
#[napi(js_name = "autoModeFlagForProviderWire")]
pub fn auto_mode_flag_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let out = &port::auto_mode_flag_for_provider(provider)?;
        w.string16(out);
        Ok(())
    })
}

/// `argsWithAutoModeFlag` over the binary wire.
#[napi(js_name = "argsWithAutoModeFlagWire")]
pub fn args_with_auto_mode_flag_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let args: Vec<String> = r.list(|r| r.string16())?;
        let auto_mode: bool = r.bool()?;
        let provider: String = r.string16()?;
        let out = &port::args_with_auto_mode_flag(args, auto_mode, provider)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

/// `hasAutoModeStance` over the binary wire.
#[napi(js_name = "hasAutoModeStanceWire")]
pub fn has_auto_mode_stance_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let args: Vec<String> = r.list(|r| r.string16())?;
        let provider: String = r.string16()?;
        let out = &port::has_auto_mode_stance(args, provider)?;
        w.bool(*out);
        Ok(())
    })
}

static S_NON_INTERACTIVE_ENV_FOR_PROVIDER_OUT: wire::Schema =
    wire::Schema::Map16(&wire::Schema::Str16);

/// `nonInteractiveEnvForProvider` over the binary wire.
#[napi(js_name = "nonInteractiveEnvForProviderWire")]
pub fn non_interactive_env_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let out = &port::non_interactive_env_for_provider(provider)?;
        wire::write_value(w, out, &S_NON_INTERACTIVE_ENV_FOR_PROVIDER_OUT)?;
        Ok(())
    })
}

static S_COMMAND_GROUPS_FOR_PROVIDER_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("title", wire::Schema::Str16),
    (
        "items",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("cmd", wire::Schema::Str16),
            ("kind", wire::Schema::Dyn),
            ("desc", wire::Schema::Str16),
            ("usage", wire::Schema::OptJs(&wire::Schema::Str16)),
        ])),
    ),
]));

/// `commandGroupsForProvider` over the binary wire.
#[napi(js_name = "commandGroupsForProviderWire")]
pub fn command_groups_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let out = &port::command_groups_for_provider(provider)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_COMMAND_GROUPS_FOR_PROVIDER_OUT.inner())?;
        }
        Ok(())
    })
}

static S_INSTALL_INFO_FOR_PROVIDER_OUT: wire::Schema = wire::Schema::Obj(&[
    ("command", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("nativeCommand", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("label", wire::Schema::Str16),
    ("docsUrl", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `installInfoForProvider` over the binary wire.
#[napi(js_name = "installInfoForProviderWire")]
pub fn install_info_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let platform: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::install_info_for_provider(provider, platform)?;
        wire::write_value(w, out, &S_INSTALL_INFO_FOR_PROVIDER_OUT)?;
        Ok(())
    })
}

/// `isDurableRole` over the binary wire.
#[napi(js_name = "isDurableRoleWire")]
pub fn is_durable_role_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::is_durable_role(text)?;
        w.bool(*out);
        Ok(())
    })
}

/// `preferredAgentRole` over the binary wire.
#[napi(js_name = "preferredAgentRoleWire")]
pub fn preferred_agent_role_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let candidate: Option<String> = r.opt_js(|r| r.string16())?;
        let fallback: Option<String> = r.opt_js(|r| r.string16())?;
        let is_god: Option<bool> = r.opt_js(|r| r.bool())?;
        let out = &port::preferred_agent_role(candidate, fallback, is_god)?;
        w.string16(out);
        Ok(())
    })
}

static S_ROLE_FOR_HIVE_SPAWN_0: wire::Schema = wire::Schema::Dyn;

/// `roleForHiveSpawn` over the binary wire.
#[napi(js_name = "roleForHiveSpawnWire")]
pub fn role_for_hive_spawn_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let agent: serde_json::Value = wire::read_value(r, &S_ROLE_FOR_HIVE_SPAWN_0)?;
        let out = &port::role_for_hive_spawn(agent)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

static S_SELECT_BROADCAST_TARGETS_0: wire::Schema = wire::Schema::Dyn;

/// `selectBroadcastTargets` over the binary wire.
#[napi(js_name = "selectBroadcastTargetsWire")]
pub fn select_broadcast_targets_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let agents: serde_json::Value = wire::read_value(r, &S_SELECT_BROADCAST_TARGETS_0)?;
        let from_id: String = r.string16()?;
        let out = &port::select_broadcast_targets(agents, from_id)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

/// `codexRemoteAliasPath` over the binary wire.
#[napi(js_name = "codexRemoteAliasPathWire")]
pub fn codex_remote_alias_path_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let real_home: String = r.string16()?;
        let agent_id: String = r.string16()?;
        let temp_root: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::codex_remote_alias_path(real_home, agent_id, temp_root)?;
        w.string16(out);
        Ok(())
    })
}

/// `codexRemoteSocketFits` over the binary wire.
#[napi(js_name = "codexRemoteSocketFitsWire")]
pub fn codex_remote_socket_fits_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let short_home: String = r.string16()?;
        let out = &port::codex_remote_socket_fits(short_home)?;
        w.bool(*out);
        Ok(())
    })
}

/// `codexRemoteEndpoint` over the binary wire.
#[napi(js_name = "codexRemoteEndpointWire")]
pub fn codex_remote_endpoint_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let short_home: String = r.string16()?;
        let out = &port::codex_remote_endpoint(short_home)?;
        w.string16(out);
        Ok(())
    })
}

/// `withCodexRemoteArgs` over the binary wire.
#[napi(js_name = "withCodexRemoteArgsWire")]
pub fn with_codex_remote_args_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let args: Vec<String> = r.list(|r| r.string16())?;
        let endpoint: String = r.string16()?;
        let out = &port::with_codex_remote_args(args, endpoint)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

/// `tokenizeCommand` over the binary wire.
#[napi(js_name = "tokenizeCommandWire")]
pub fn tokenize_command_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let command: String = r.string16()?;
        let out = &port::tokenize_command(command)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

static S_PLAN_OP_FOR_1: wire::Schema = wire::Schema::Dyn;

/// `planOpFor` over the binary wire.
#[napi(js_name = "planOpForWire")]
pub fn plan_op_for_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let name: String = r.string16()?;
        let input: serde_json::Value = wire::read_value(r, &S_PLAN_OP_FOR_1)?;
        let out = &port::plan_op_for(name, input)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_DERIVE_PLAN_0: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);
static S_DERIVE_PLAN_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("title", wire::Schema::Str16),
    ("activeForm", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("status", wire::Schema::Str16),
]));

/// `derivePlan` over the binary wire.
#[napi(js_name = "derivePlanWire")]
pub fn derive_plan_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let entries: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_DERIVE_PLAN_0.inner()))?;
        let out = &port::derive_plan(entries)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_DERIVE_PLAN_OUT.inner())?;
        }
        Ok(())
    })
}

static S_SUMMARIZE_TOOL_INPUT_1: wire::Schema = wire::Schema::Dyn;

/// `summarizeToolInput` over the binary wire.
#[napi(js_name = "summarizeToolInputWire")]
pub fn summarize_tool_input_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let name: String = r.string16()?;
        let input: serde_json::Value = wire::read_value(r, &S_SUMMARIZE_TOOL_INPUT_1)?;
        let out = &port::summarize_tool_input(name, input)?;
        w.string16(out);
        Ok(())
    })
}

static S_TOOL_TARGETS_1: wire::Schema = wire::Schema::Dyn;

/// `toolTargets` over the binary wire.
#[napi(js_name = "toolTargetsWire")]
pub fn tool_targets_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let name: String = r.string16()?;
        let input: serde_json::Value = wire::read_value(r, &S_TOOL_TARGETS_1)?;
        let out = &port::tool_targets(name, input)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

/// `cleanUserText` over the binary wire.
#[napi(js_name = "cleanUserTextWire")]
pub fn clean_user_text_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let raw: String = r.string16()?;
        let out = &port::clean_user_text(raw)?;
        w.string16(out);
        Ok(())
    })
}

static S_PARSE_TRANSCRIPT_RECORD_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_TRANSCRIPT_RECORD_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `parseTranscriptRecord` over the binary wire.
#[napi(js_name = "parseTranscriptRecordWire")]
pub fn parse_transcript_record_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let rec: serde_json::Value = wire::read_value(r, &S_PARSE_TRANSCRIPT_RECORD_0)?;
        let out = &port::parse_transcript_record(rec)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_PARSE_TRANSCRIPT_RECORD_OUT.inner())?;
        }
        Ok(())
    })
}

static S_PARSE_TRANSCRIPT_CHUNK_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `parseTranscriptChunk` over the binary wire.
#[napi(js_name = "parseTranscriptChunkWire")]
pub fn parse_transcript_chunk_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let out = &port::parse_transcript_chunk(text)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_PARSE_TRANSCRIPT_CHUNK_OUT.inner())?;
        }
        Ok(())
    })
}

static S_FOLD_CONVERSATION_0: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);
static S_FOLD_CONVERSATION_1: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);
static S_FOLD_CONVERSATION_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `foldConversation` over the binary wire.
#[napi(js_name = "foldConversationWire")]
pub fn fold_conversation_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let prev: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_FOLD_CONVERSATION_0.inner()))?;
        let items: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_FOLD_CONVERSATION_1.inner()))?;
        let out = &port::fold_conversation(prev, items)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_FOLD_CONVERSATION_OUT.inner())?;
        }
        Ok(())
    })
}

static S_FIND_AGENT_MENTIONS_1: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
]));
static S_FIND_AGENT_MENTIONS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("name", wire::Schema::Str16),
]));

/// `findAgentMentions` over the binary wire.
#[napi(js_name = "findAgentMentionsWire")]
pub fn find_agent_mentions_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let agents: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_FIND_AGENT_MENTIONS_1.inner()))?;
        let self_id: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::find_agent_mentions(text, agents, self_id)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_FIND_AGENT_MENTIONS_OUT.inner())?;
        }
        Ok(())
    })
}

static S_IS_EFFORT_LEVEL_0: wire::Schema = wire::Schema::Dyn;

/// `isEffortLevel` over the binary wire.
#[napi(js_name = "isEffortLevelWire")]
pub fn is_effort_level_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let v: serde_json::Value = wire::read_value(r, &S_IS_EFFORT_LEVEL_0)?;
        let out = &port::is_effort_level(v)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

static S_EFFORT_LEVELS_FOR_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `effortLevelsFor` over the binary wire.
#[napi(js_name = "effortLevelsForWire")]
pub fn effort_levels_for_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::effort_levels_for(provider)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_EFFORT_LEVELS_FOR_OUT.inner())?;
        }
        Ok(())
    })
}

/// `effortFor` over the binary wire.
#[napi(js_name = "effortForWire")]
pub fn effort_for_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: Option<String> = r.opt_js(|r| r.string16())?;
        let effort: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::effort_for(provider, effort)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

/// `effortArg` over the binary wire.
#[napi(js_name = "effortArgWire")]
pub fn effort_arg_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: Option<String> = r.opt_js(|r| r.string16())?;
        let effort: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::effort_arg(provider, effort)?;
        w.string16(out);
        Ok(())
    })
}

static S_CLASSIFY_ENGINE_AVAILABILITY_0: wire::Schema =
    wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
        ("found", wire::Schema::Bool),
        ("path", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("detail", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("installCommand", wire::Schema::Str16),
    ])));
static S_CLASSIFY_ENGINE_AVAILABILITY_OUT: wire::Schema = wire::Schema::Obj(&[
    ("state", wire::Schema::Str16),
    ("path", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("installCommand", wire::Schema::Str16),
    ("docsUrl", wire::Schema::OptJs(&wire::Schema::Str16)),
]);

/// `classifyEngineAvailability` over the binary wire.
#[napi(js_name = "classifyEngineAvailabilityWire")]
pub fn classify_engine_availability_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let statuses: Option<Vec<serde_json::Value>> = r.opt_js(|r| {
            r.list(|r| wire::read_value(r, S_CLASSIFY_ENGINE_AVAILABILITY_0.inner().inner()))
        })?;
        let provider: String = r.string16()?;
        let out = &port::classify_engine_availability(statuses, provider)?;
        wire::write_value(w, out, &S_CLASSIFY_ENGINE_AVAILABILITY_OUT)?;
        Ok(())
    })
}

static S_ENGINE_BLOCKS_ONBOARDING_0: wire::Schema = wire::Schema::Dyn;

/// `engineBlocksOnboarding` over the binary wire.
#[napi(js_name = "engineBlocksOnboardingWire")]
pub fn engine_blocks_onboarding_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let a: serde_json::Value = wire::read_value(r, &S_ENGINE_BLOCKS_ONBOARDING_0)?;
        let out = &port::engine_blocks_onboarding(a)?;
        w.bool(*out);
        Ok(())
    })
}

static S_ENGINE_AVAILABILITY_BADGE_0: wire::Schema = wire::Schema::Dyn;

/// `engineAvailabilityBadge` over the binary wire.
#[napi(js_name = "engineAvailabilityBadgeWire")]
pub fn engine_availability_badge_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let a: serde_json::Value = wire::read_value(r, &S_ENGINE_AVAILABILITY_BADGE_0)?;
        let out = &port::engine_availability_badge(a)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_ENGINE_AVAILABILITY_MESSAGE_0: wire::Schema = wire::Schema::Dyn;

/// `engineAvailabilityMessage` over the binary wire.
#[napi(js_name = "engineAvailabilityMessageWire")]
pub fn engine_availability_message_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let a: serde_json::Value = wire::read_value(r, &S_ENGINE_AVAILABILITY_MESSAGE_0)?;
        let label: String = r.string16()?;
        let out = &port::engine_availability_message(a, label)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `formatBytes` over the binary wire.
#[napi(js_name = "formatBytesWire")]
pub fn format_bytes_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let n: f64 = r.f64()?;
        let out = &port::format_bytes(n)?;
        w.string16(out);
        Ok(())
    })
}

/// `resolveGodName` over the binary wire.
#[napi(js_name = "resolveGodNameWire")]
pub fn resolve_god_name_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let persisted_name: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::resolve_god_name(persisted_name)?;
        w.string16(out);
        Ok(())
    })
}

/// `isSafeRelPath` over the binary wire.
#[napi(js_name = "isSafeRelPathWire")]
pub fn is_safe_rel_path_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let p: String = r.string16()?;
        let out = &port::is_safe_rel_path(p)?;
        w.bool(*out);
        Ok(())
    })
}

static S_VALIDATE_HIRE_MANIFEST_0: wire::Schema = wire::Schema::Dyn;
static S_VALIDATE_HIRE_MANIFEST_OUT: wire::Schema = wire::Schema::Obj(&[
    ("ok", wire::Schema::Bool),
    (
        "manifest",
        wire::Schema::OptJs(&wire::Schema::Obj(&[
            ("spec", wire::Schema::Dyn),
            ("name", wire::Schema::Str16),
            ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("goal", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("accent", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("provider", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("effort", wire::Schema::Dyn),
            (
                "commandFlags",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "capabilities",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("isolate", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("author", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("homepage", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "skills",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "mcpServers",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("workdir", wire::Schema::OptJs(&wire::Schema::Str16)),
        ])),
    ),
    ("errors", wire::Schema::List(&wire::Schema::Str16)),
    (
        "consentRequired",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
]);

/// `validateHireManifest` over the binary wire.
#[napi(js_name = "validateHireManifestWire")]
pub fn validate_hire_manifest_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let raw: serde_json::Value = wire::read_value(r, &S_VALIDATE_HIRE_MANIFEST_0)?;
        let out = &port::validate_hire_manifest(raw)?;
        wire::write_value(w, out, &S_VALIDATE_HIRE_MANIFEST_OUT)?;
        Ok(())
    })
}

static S_ENQUEUE_HIRES_0: wire::Schema = wire::Schema::Dyn;
static S_ENQUEUE_HIRES_1: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("spec", wire::Schema::Dyn),
    ("name", wire::Schema::Str16),
    ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("goal", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("accent", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("provider", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("effort", wire::Schema::Dyn),
    (
        "commandFlags",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    (
        "capabilities",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("isolate", wire::Schema::OptJs(&wire::Schema::Bool)),
    ("author", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("homepage", wire::Schema::OptJs(&wire::Schema::Str16)),
    (
        "skills",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    (
        "mcpServers",
        wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
    ),
    ("workdir", wire::Schema::OptJs(&wire::Schema::Str16)),
]));
static S_ENQUEUE_HIRES_OUT: wire::Schema = wire::Schema::Obj(&[
    (
        "pending",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("spec", wire::Schema::Dyn),
            ("name", wire::Schema::Str16),
            ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("goal", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("accent", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("provider", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("effort", wire::Schema::Dyn),
            (
                "commandFlags",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "capabilities",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("isolate", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("author", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("homepage", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "skills",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "mcpServers",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("workdir", wire::Schema::OptJs(&wire::Schema::Str16)),
        ])),
    ),
    ("reviewed", wire::Schema::Num),
]);

/// `enqueueHires` over the binary wire.
#[napi(js_name = "enqueueHiresWire")]
pub fn enqueue_hires_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let queue: serde_json::Value = wire::read_value(r, &S_ENQUEUE_HIRES_0)?;
        let incoming: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_ENQUEUE_HIRES_1.inner()))?;
        let out = &port::enqueue_hires(queue, incoming)?;
        wire::write_value(w, out, &S_ENQUEUE_HIRES_OUT)?;
        Ok(())
    })
}

static S_FINISH_CURRENT_HIRE_0: wire::Schema = wire::Schema::Dyn;
static S_FINISH_CURRENT_HIRE_OUT: wire::Schema = wire::Schema::Obj(&[
    (
        "pending",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("spec", wire::Schema::Dyn),
            ("name", wire::Schema::Str16),
            ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("goal", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("accent", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("provider", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("effort", wire::Schema::Dyn),
            (
                "commandFlags",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "capabilities",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("isolate", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("author", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("homepage", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "skills",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "mcpServers",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("workdir", wire::Schema::OptJs(&wire::Schema::Str16)),
        ])),
    ),
    ("reviewed", wire::Schema::Num),
]);

/// `finishCurrentHire` over the binary wire.
#[napi(js_name = "finishCurrentHireWire")]
pub fn finish_current_hire_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let queue: serde_json::Value = wire::read_value(r, &S_FINISH_CURRENT_HIRE_0)?;
        let out = &port::finish_current_hire(queue)?;
        wire::write_value(w, out, &S_FINISH_CURRENT_HIRE_OUT)?;
        Ok(())
    })
}

static S_CLEAR_HIRE_QUEUE_0: wire::Schema = wire::Schema::Dyn;
static S_CLEAR_HIRE_QUEUE_OUT: wire::Schema = wire::Schema::Obj(&[
    (
        "pending",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("spec", wire::Schema::Dyn),
            ("name", wire::Schema::Str16),
            ("description", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("goal", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("accent", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("provider", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("model", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("effort", wire::Schema::Dyn),
            (
                "commandFlags",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "capabilities",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("isolate", wire::Schema::OptJs(&wire::Schema::Bool)),
            ("author", wire::Schema::OptJs(&wire::Schema::Str16)),
            ("homepage", wire::Schema::OptJs(&wire::Schema::Str16)),
            (
                "skills",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            (
                "mcpServers",
                wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Str16)),
            ),
            ("workdir", wire::Schema::OptJs(&wire::Schema::Str16)),
        ])),
    ),
    ("reviewed", wire::Schema::Num),
]);

/// `clearHireQueue` over the binary wire.
#[napi(js_name = "clearHireQueueWire")]
pub fn clear_hire_queue_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let _queue: serde_json::Value = wire::read_value(r, &S_CLEAR_HIRE_QUEUE_0)?;
        let out = &port::clear_hire_queue(_queue)?;
        wire::write_value(w, out, &S_CLEAR_HIRE_QUEUE_OUT)?;
        Ok(())
    })
}

static S_HIRE_QUEUE_PROGRESS_0: wire::Schema = wire::Schema::Dyn;
static S_HIRE_QUEUE_PROGRESS_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("current", wire::Schema::Num),
    ("total", wire::Schema::Num),
]));

/// `hireQueueProgress` over the binary wire.
#[napi(js_name = "hireQueueProgressWire")]
pub fn hire_queue_progress_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let queue: serde_json::Value = wire::read_value(r, &S_HIRE_QUEUE_PROGRESS_0)?;
        let out = &port::hire_queue_progress(queue)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_HIRE_QUEUE_PROGRESS_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `inboxNudgeText` over the binary wire.
#[napi(js_name = "inboxNudgeTextWire")]
pub fn inbox_nudge_text_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let ids: Vec<String> = r.list(|r| r.string16())?;
        let out = &port::inbox_nudge_text(ids)?;
        w.string16(out);
        Ok(())
    })
}

/// `isInboxNudge` over the binary wire.
#[napi(js_name = "isInboxNudgeWire")]
pub fn is_inbox_nudge_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let out = &port::is_inbox_nudge(text)?;
        w.bool(*out);
        Ok(())
    })
}

/// `parseInboxNudge` over the binary wire.
#[napi(js_name = "parseInboxNudgeWire")]
pub fn parse_inbox_nudge_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let out = &port::parse_inbox_nudge(text)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.tag(1);
                w.count(x0.len());
                for x1 in x0.iter() {
                    w.string16(x1);
                }
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_VALIDATE_HOOK_EVENT_0: wire::Schema = wire::Schema::Dyn;

/// `validateHookEvent` over the binary wire.
#[napi(js_name = "validateHookEventWire")]
pub fn validate_hook_event_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_VALIDATE_HOOK_EVENT_0)?;
        let out = &port::validate_hook_event(value)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

/// `extensionOf` over the binary wire.
#[napi(js_name = "extensionOfWire")]
pub fn extension_of_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let p: String = r.string16()?;
        let out = &port::extension_of(p)?;
        w.string16(out);
        Ok(())
    })
}

/// `imageMimeForPath` over the binary wire.
#[napi(js_name = "imageMimeForPathWire")]
pub fn image_mime_for_path_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let p: String = r.string16()?;
        let out = &port::image_mime_for_path(p)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `isImagePath` over the binary wire.
#[napi(js_name = "isImagePathWire")]
pub fn is_image_path_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let p: String = r.string16()?;
        let out = &port::is_image_path(p)?;
        w.bool(*out);
        Ok(())
    })
}

/// `isSvgPath` over the binary wire.
#[napi(js_name = "isSvgPathWire")]
pub fn is_svg_path_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let p: String = r.string16()?;
        let out = &port::is_svg_path(p)?;
        w.bool(*out);
        Ok(())
    })
}

/// `formatImageBytes` over the binary wire.
#[napi(js_name = "formatImageBytesWire")]
pub fn format_image_bytes_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let n: f64 = r.f64()?;
        let out = &port::format_image_bytes(n)?;
        w.string16(out);
        Ok(())
    })
}

/// `isComposingKey` over the binary wire.
#[napi(js_name = "isComposingKeyWire")]
pub fn is_composing_key_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let e: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
        let out = &port::is_composing_key(e)?;
        w.bool(*out);
        Ok(())
    })
}

static S_MCP_CATALOG_ENTRY_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("label", wire::Schema::Str16),
    ("description", wire::Schema::Str16),
    (
        "spec",
        wire::Schema::Obj(&[
            ("command", wire::Schema::Str16),
            ("args", wire::Schema::List(&wire::Schema::Str16)),
            (
                "env",
                wire::Schema::OptJs(&wire::Schema::Map16(&wire::Schema::Str16)),
            ),
        ]),
    ),
    ("tier", wire::Schema::Str16),
    ("defaultEnabled", wire::Schema::Bool),
]));

/// `mcpCatalogEntry` over the binary wire.
#[napi(js_name = "mcpCatalogEntryWire")]
pub fn mcp_catalog_entry_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let id: String = r.string16()?;
        let out = &port::mcp_catalog_entry(id)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_MCP_CATALOG_ENTRY_OUT.inner())?;
            }
            None => w.tag(0),
        }
        Ok(())
    })
}

/// `isSafeReadonlyMcp` over the binary wire.
#[napi(js_name = "isSafeReadonlyMcpWire")]
pub fn is_safe_readonly_mcp_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let id: String = r.string16()?;
        let out = &port::is_safe_readonly_mcp(id)?;
        w.bool(*out);
        Ok(())
    })
}

static S_DEFAULT_MCP_DEFAULTS_OUT: wire::Schema =
    wire::Schema::Map16(&wire::Schema::Obj(&[("enabled", wire::Schema::Bool)]));

/// `defaultMcpDefaults` over the binary wire.
#[napi(js_name = "defaultMcpDefaultsWire")]
pub fn default_mcp_defaults_wire() -> napi::Result<f64> {
    wire_io(|_r, w| {
        let out = &port::default_mcp_defaults()?;
        wire::write_value(w, out, &S_DEFAULT_MCP_DEFAULTS_OUT)?;
        Ok(())
    })
}

static S_PARSE_MODEL_CATALOG_0: wire::Schema = wire::Schema::Dyn;
static S_PARSE_MODEL_CATALOG_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("version", wire::Schema::Num),
    (
        "providers",
        wire::Schema::Map16(&wire::Schema::List(&wire::Schema::Dyn)),
    ),
]));

/// `parseModelCatalog` over the binary wire.
#[napi(js_name = "parseModelCatalogWire")]
pub fn parse_model_catalog_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let raw: serde_json::Value = wire::read_value(r, &S_PARSE_MODEL_CATALOG_0)?;
        let out = &port::parse_model_catalog(raw)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_PARSE_MODEL_CATALOG_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_CONTEXT_COMMANDS_FOR_PROVIDER_OUT: wire::Schema = wire::Schema::Obj(&[
    ("compact", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("clear", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("compactTakesFocus", wire::Schema::Bool),
]);

/// `contextCommandsForProvider` over the binary wire.
#[napi(js_name = "contextCommandsForProviderWire")]
pub fn context_commands_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let out = &port::context_commands_for_provider(provider)?;
        wire::write_value(w, out, &S_CONTEXT_COMMANDS_FOR_PROVIDER_OUT)?;
        Ok(())
    })
}

/// `compactionCommandForProvider` over the binary wire.
#[napi(js_name = "compactionCommandForProviderWire")]
pub fn compaction_command_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let message: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::compaction_command_for_provider(provider, message)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `isCompactionCommand` over the binary wire.
#[napi(js_name = "isCompactionCommandWire")]
pub fn is_compaction_command_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let out = &port::is_compaction_command(text)?;
        w.bool(*out);
        Ok(())
    })
}

/// `clearCommandForProvider` over the binary wire.
#[napi(js_name = "clearCommandForProviderWire")]
pub fn clear_command_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let message: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::clear_command_for_provider(provider, message)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `remoteControlCommandForProvider` over the binary wire.
#[napi(js_name = "remoteControlCommandForProviderWire")]
pub fn remote_control_command_for_provider_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let session_name: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::remote_control_command_for_provider(provider, session_name)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.string16(x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `terminalReadySettleMs` over the binary wire.
#[napi(js_name = "terminalReadySettleMsWire")]
pub fn terminal_ready_settle_ms_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let provider: String = r.string16()?;
        let out = &port::terminal_ready_settle_ms(provider)?;
        w.f64(*out);
        Ok(())
    })
}

/// `terminalReadyToReceive` over the binary wire.
#[napi(js_name = "terminalReadyToReceiveWire")]
pub fn terminal_ready_to_receive_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let has_output: Option<bool> = r.opt_js(|r| r.bool())?;
        let elapsed_ms: f64 = r.f64()?;
        let provider: String = r.string16()?;
        let out = &port::terminal_ready_to_receive(has_output, elapsed_ms, provider)?;
        w.bool(*out);
        Ok(())
    })
}

/// `ptyIdFor` over the binary wire.
#[napi(js_name = "ptyIdForWire")]
pub fn pty_id_for_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let key: String = r.string16()?;
        let agent_id: String = r.string16()?;
        let out = &port::pty_id_for(key, agent_id)?;
        w.string16(out);
        Ok(())
    })
}

/// `isPtyIdOfHive` over the binary wire.
#[napi(js_name = "isPtyIdOfHiveWire")]
pub fn is_pty_id_of_hive_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let id: String = r.string16()?;
        let key: String = r.string16()?;
        let out = &port::is_pty_id_of_hive(id, key)?;
        w.bool(*out);
        Ok(())
    })
}

/// `godPtyIdFor` over the binary wire.
#[napi(js_name = "godPtyIdForWire")]
pub fn god_pty_id_for_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let key: String = r.string16()?;
        let out = &port::god_pty_id_for(key)?;
        w.string16(out);
        Ok(())
    })
}

/// `isGodPtyId` over the binary wire.
#[napi(js_name = "isGodPtyIdWire")]
pub fn is_god_pty_id_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let id: String = r.string16()?;
        let out = &port::is_god_pty_id(id)?;
        w.bool(*out);
        Ok(())
    })
}

/// `parseVersion` over the binary wire.
#[napi(js_name = "parseVersionWire")]
pub fn parse_version_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let v: String = r.string16()?;
        let out = &port::parse_version(v)?;
        wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
        Ok(())
    })
}

/// `isNewer` over the binary wire.
#[napi(js_name = "isNewerWire")]
pub fn is_newer_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let candidate: String = r.string16()?;
        let current: String = r.string16()?;
        let out = &port::is_newer(candidate, current)?;
        w.bool(*out);
        Ok(())
    })
}

/// `tabLabel` over the binary wire.
#[napi(js_name = "tabLabelWire")]
pub fn tab_label_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let repo_root: Option<String> = r.opt_js(|r| r.string16())?;
        let out = &port::tab_label(repo_root)?;
        w.string16(out);
        Ok(())
    })
}

static S_IS_OUTSIDE_0: wire::Schema = wire::Schema::Dyn;
static S_IS_OUTSIDE_1: wire::Schema = wire::Schema::Dyn;

/// `isOutside` over the binary wire.
#[napi(js_name = "isOutsideWire")]
pub fn is_outside_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let p: serde_json::Value = wire::read_value(r, &S_IS_OUTSIDE_0)?;
        let b: serde_json::Value = wire::read_value(r, &S_IS_OUTSIDE_1)?;
        let out = &port::is_outside(p, b)?;
        w.bool(*out);
        Ok(())
    })
}

static S_MERGE_TASK_LEDGER_0: wire::Schema = wire::Schema::Dyn;
static S_MERGE_TASK_LEDGER_1: wire::Schema = wire::Schema::Dyn;
static S_MERGE_TASK_LEDGER_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `mergeTaskLedger` over the binary wire.
#[napi(js_name = "mergeTaskLedgerWire")]
pub fn merge_task_ledger_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let existing: serde_json::Value = wire::read_value(r, &S_MERGE_TASK_LEDGER_0)?;
        let incoming: serde_json::Value = wire::read_value(r, &S_MERGE_TASK_LEDGER_1)?;
        let out = &port::merge_task_ledger(existing, incoming)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_MERGE_TASK_LEDGER_OUT.inner())?;
        }
        Ok(())
    })
}

static S_PATCH_TASK_IN_LEDGER_0: wire::Schema = wire::Schema::Dyn;
static S_PATCH_TASK_IN_LEDGER_2: wire::Schema = wire::Schema::Dyn;
static S_PATCH_TASK_IN_LEDGER_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

/// `patchTaskInLedger` over the binary wire.
#[napi(js_name = "patchTaskInLedgerWire")]
pub fn patch_task_in_ledger_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let raw_tasks: serde_json::Value = wire::read_value(r, &S_PATCH_TASK_IN_LEDGER_0)?;
        let id: String = r.string16()?;
        let patch: serde_json::Value = wire::read_value(r, &S_PATCH_TASK_IN_LEDGER_2)?;
        let out = &port::patch_task_in_ledger(raw_tasks, id, patch)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_PATCH_TASK_IN_LEDGER_OUT.inner())?;
        }
        Ok(())
    })
}

static S_BUILD_TEAM_PROMPT_0: wire::Schema = wire::Schema::Dyn;

/// `buildTeamPrompt` over the binary wire.
#[napi(js_name = "buildTeamPromptWire")]
pub fn build_team_prompt_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let input: serde_json::Value = wire::read_value(r, &S_BUILD_TEAM_PROMPT_0)?;
        let out = &port::build_team_prompt(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_BUILD_AGENT_DRAFT_PROMPT_0: wire::Schema = wire::Schema::Dyn;

/// `buildAgentDraftPrompt` over the binary wire.
#[napi(js_name = "buildAgentDraftPromptWire")]
pub fn build_agent_draft_prompt_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let input: serde_json::Value = wire::read_value(r, &S_BUILD_AGENT_DRAFT_PROMPT_0)?;
        let out = &port::build_agent_draft_prompt(input)?;
        w.string16(out);
        Ok(())
    })
}

static S_PARSE_TEAM_RESPONSE_OUT: wire::Schema = wire::Schema::Dyn;

/// `parseTeamResponse` over the binary wire.
#[napi(js_name = "parseTeamResponseWire")]
pub fn parse_team_response_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let out = &port::parse_team_response(text)?;
        wire::write_value(w, out, &S_PARSE_TEAM_RESPONSE_OUT)?;
        Ok(())
    })
}

static S_DETECT_TERMINAL_MENU_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("question", wire::Schema::Str16),
    (
        "options",
        wire::Schema::List(&wire::Schema::Obj(&[
            ("index", wire::Schema::Num),
            ("number", wire::Schema::OptJs(&wire::Schema::Num)),
            ("label", wire::Schema::Str16),
        ])),
    ),
    ("selected", wire::Schema::Num),
    ("key", wire::Schema::Str16),
]));

/// `detectTerminalMenu` over the binary wire.
#[napi(js_name = "detectTerminalMenuWire")]
pub fn detect_terminal_menu_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let screen: Vec<String> = r.list(|r| r.string16())?;
        let out = &port::detect_terminal_menu(screen)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_DETECT_TERMINAL_MENU_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_MENU_KEYSTROKES_0: wire::Schema = wire::Schema::Dyn;

/// `menuKeystrokes` over the binary wire.
#[napi(js_name = "menuKeystrokesWire")]
pub fn menu_keystrokes_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let menu: serde_json::Value = wire::read_value(r, &S_MENU_KEYSTROKES_0)?;
        let target: f64 = r.f64()?;
        let out = &port::menu_keystrokes(menu, target)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            w.string16(x0);
        }
        Ok(())
    })
}

/// `stripUrlToken` over the binary wire.
#[napi(js_name = "stripUrlTokenWire")]
pub fn strip_url_token_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let raw: String = r.string16()?;
        let out = &port::strip_url_token(raw)?;
        w.string16(out);
        Ok(())
    })
}

static S_TERMINAL_LINK_SPANS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("kind", wire::Schema::Str16),
    ("token", wire::Schema::Str16),
    ("raw", wire::Schema::Str16),
    ("start", wire::Schema::Num),
    ("end", wire::Schema::Num),
]));

/// `terminalLinkSpans` over the binary wire.
#[napi(js_name = "terminalLinkSpansWire")]
pub fn terminal_link_spans_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let text: String = r.string16()?;
        let out = &port::terminal_link_spans(text)?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_TERMINAL_LINK_SPANS_OUT.inner())?;
        }
        Ok(())
    })
}

/// `stripPathToken` over the binary wire.
#[napi(js_name = "stripPathTokenWire")]
pub fn strip_path_token_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let raw: String = r.string16()?;
        let out = &port::strip_path_token(raw)?;
        w.string16(out);
        Ok(())
    })
}

/// `isPathToken` over the binary wire.
#[napi(js_name = "isPathTokenWire")]
pub fn is_path_token_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let token: String = r.string16()?;
        let out = &port::is_path_token(token)?;
        w.bool(*out);
        Ok(())
    })
}

/// `classifyPathToken` over the binary wire.
#[napi(js_name = "classifyPathTokenWire")]
pub fn classify_path_token_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let token: String = r.string16()?;
        let out = &port::classify_path_token(token)?;
        w.string16(out);
        Ok(())
    })
}

static S_RESOLVE_TERMINAL_THEME_0: wire::Schema = wire::Schema::Dyn;

/// `resolveTerminalTheme` over the binary wire.
#[napi(js_name = "resolveTerminalThemeWire")]
pub fn resolve_terminal_theme_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let configured: serde_json::Value = wire::read_value(r, &S_RESOLVE_TERMINAL_THEME_0)?;
        let out = &port::resolve_terminal_theme(configured)?;
        w.string16(out);
        Ok(())
    })
}

static S_TOOL_CATALOG_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("id", wire::Schema::Str16),
    ("bin", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("label", wire::Schema::Str16),
    ("kind", wire::Schema::Str16),
    ("why", wire::Schema::Str16),
    ("essential", wire::Schema::Bool),
    (
        "install",
        wire::Schema::Obj(&[
            ("posix", wire::Schema::Str16),
            ("win32", wire::Schema::Str16),
        ]),
    ),
    ("note", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("docsUrl", wire::Schema::OptJs(&wire::Schema::Str16)),
]));

/// `toolCatalog` over the binary wire.
#[napi(js_name = "toolCatalogWire")]
pub fn tool_catalog_wire() -> napi::Result<f64> {
    wire_io(|_r, w| {
        let out = &port::tool_catalog()?;
        w.tag(1);
        w.count(out.len());
        for x0 in out.iter() {
            wire::write_value(w, x0, S_TOOL_CATALOG_OUT.inner())?;
        }
        Ok(())
    })
}

static S_SETUP_PROMPT_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
    ("found", wire::Schema::Bool),
    ("path", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("detail", wire::Schema::OptJs(&wire::Schema::Str16)),
    ("installCommand", wire::Schema::Str16),
]));

/// `setupPrompt` over the binary wire.
#[napi(js_name = "setupPromptWire")]
pub fn setup_prompt_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let missing: Vec<serde_json::Value> =
            r.list(|r| wire::read_value(r, S_SETUP_PROMPT_0.inner()))?;
        let out = &port::setup_prompt(missing)?;
        w.string16(out);
        Ok(())
    })
}

static S_NORMALIZE_WEEKLY_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALIZE_WEEKLY_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
    ("days", wire::Schema::List(&wire::Schema::Num)),
    ("minute", wire::Schema::Num),
]));

/// `normalizeWeekly` over the binary wire.
#[napi(js_name = "normalizeWeeklyWire")]
pub fn normalize_weekly_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let w: serde_json::Value = wire::read_value(r, &S_NORMALIZE_WEEKLY_0)?;
        let out = &port::normalize_weekly(w)?;
        match out {
            Some(x0) => {
                w.tag(1);
                wire::write_value(w, x0, S_NORMALIZE_WEEKLY_OUT.inner())?;
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

/// `formatMinute` over the binary wire.
#[napi(js_name = "formatMinuteWire")]
pub fn format_minute_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let minute: f64 = r.f64()?;
        let out = &port::format_minute(minute)?;
        w.string16(out);
        Ok(())
    })
}

static S_FORMAT_WEEKLY_0: wire::Schema = wire::Schema::Dyn;

/// `formatWeekly` over the binary wire.
#[napi(js_name = "formatWeeklyWire")]
pub fn format_weekly_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let w: serde_json::Value = wire::read_value(r, &S_FORMAT_WEEKLY_0)?;
        let out = &port::format_weekly(w)?;
        w.string16(out);
        Ok(())
    })
}

static S_NEXT_WEEKLY_FIRE_MS_0: wire::Schema = wire::Schema::Dyn;

/// `nextWeeklyFireMs` over the binary wire.
#[napi(js_name = "nextWeeklyFireMsWire")]
pub fn next_weekly_fire_ms_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let w: serde_json::Value = wire::read_value(r, &S_NEXT_WEEKLY_FIRE_MS_0)?;
        let now_ms: f64 = r.f64()?;
        let out = &port::next_weekly_fire_ms(w, now_ms)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.f64(*x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_PREVIOUS_WEEKLY_FIRE_MS_0: wire::Schema = wire::Schema::Dyn;

/// `previousWeeklyFireMs` over the binary wire.
#[napi(js_name = "previousWeeklyFireMsWire")]
pub fn previous_weekly_fire_ms_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let w: serde_json::Value = wire::read_value(r, &S_PREVIOUS_WEEKLY_FIRE_MS_0)?;
        let now_ms: f64 = r.f64()?;
        let out = &port::previous_weekly_fire_ms(w, now_ms)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.f64(*x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}

static S_WEEKLY_DELAY_MS_0: wire::Schema = wire::Schema::Dyn;

/// `weeklyDelayMs` over the binary wire.
#[napi(js_name = "weeklyDelayMsWire")]
pub fn weekly_delay_ms_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let w: serde_json::Value = wire::read_value(r, &S_WEEKLY_DELAY_MS_0)?;
        let now_ms: f64 = r.f64()?;
        let last_fired_at: Option<f64> = r.opt_js(|r| r.f64())?;
        let out = &port::weekly_delay_ms(w, now_ms, last_fired_at)?;
        match out {
            Some(x0) => {
                w.tag(1);
                w.f64(*x0);
            }
            None => w.tag(2),
        }
        Ok(())
    })
}
