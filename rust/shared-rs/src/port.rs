//! The Rust port of `src/shared/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

/// Port of `agentBranchFor` (`src/shared/agentBranch.ts:4`).
pub fn agent_branch_for(wt_path: String) -> Result<String, String> {
    let _ = &wt_path;
    unimplemented!("port `agentBranchFor` from src/shared/agentBranch.ts")
}

/// Port of `isAgentProvider` (`src/shared/agentProvider.ts:326`).
pub fn is_agent_provider(value: serde_json::Value) -> Result<bool, String> {
    let _ = &value;
    unimplemented!("port `isAgentProvider` from src/shared/agentProvider.ts")
}

/// Port of `normalizeAgentProvider` (`src/shared/agentProvider.ts:339`).
pub fn normalize_agent_provider(value: serde_json::Value) -> Result<Option<String>, String> {
    let _ = &value;
    unimplemented!("port `normalizeAgentProvider` from src/shared/agentProvider.ts")
}

/// Port of `providerPreset` (`src/shared/agentProvider.ts:356`).
pub fn provider_preset(provider: String) -> Result<serde_json::Value, String> {
    let v = match provider.as_str() {
        "codex" => serde_json::json!({"id":"codex","hiveAware":false,"canReceiveInbox":true,"hookBridge":"codex","positionalInitialPrompt":true}),
        "gemini" => serde_json::json!({"id":"gemini","hiveAware":false,"canReceiveInbox":true,"bridge":{"kind":"hooks","shim":"gemini"},"initialPromptFlag":"-i"}),
        "opencode" => serde_json::json!({"id":"opencode","hiveAware":false,"canReceiveInbox":true,"bridge":{"kind":"hooks","shim":"opencode"},"initialPromptFlag":"--prompt"}),
        "custom" => serde_json::json!({"id":"custom","hiveAware":false,"canReceiveInbox":false}),
        _ => serde_json::json!({"id":"claude","hiveAware":true,"canReceiveInbox":true}),
    };
    Ok(v)
}

/// Port of `isClaudeProvider` (`src/shared/agentProvider.ts:362`).
pub fn is_claude_provider(provider: Option<String>) -> Result<bool, String> {
    Ok(provider.as_deref() == Some("claude"))
}

/// Port of `isHiveAwareProvider` (`src/shared/agentProvider.ts:367`).
pub fn is_hive_aware_provider(provider: Option<String>) -> Result<bool, String> {
    Ok(provider_preset(provider.unwrap_or_else(|| "claude".into()))?["hiveAware"] == true)
}

/// Port of `canReceiveInbox` (`src/shared/agentProvider.ts:374`).
pub fn can_receive_inbox(provider: Option<String>) -> Result<bool, String> {
    Ok(provider_preset(provider.unwrap_or_else(|| "claude".into()))?["canReceiveInbox"] == true)
}

/// Port of `inferAgentProvider` (`src/shared/agentProvider.ts:387`).
pub fn infer_agent_provider(
    command: Option<String>,
    explicit: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&command, &explicit);
    unimplemented!("port `inferAgentProvider` from src/shared/agentProvider.ts")
}

/// Port of `bridgeOf` (`src/shared/agentProvider.ts:404`).
pub fn bridge_of(provider: Option<String>) -> Result<Option<serde_json::Value>, String> {
    let p = provider_preset(provider.unwrap_or_else(|| "claude".into()))?;
    if let Some(b) = p.get("bridge") { return Ok(Some(b.clone())); }
    if let Some(h) = p.get("hookBridge") { return Ok(Some(serde_json::json!({"kind":"hooks","shim":h}))); }
    Ok(None)
}

/// Port of `defaultCommandForProvider` (`src/shared/agentProvider.ts:411`).
pub fn default_command_for_provider(
    provider: String,
    fallback: Option<String>,
) -> Result<String, String> {
    let _ = (&provider, &fallback);
    unimplemented!("port `defaultCommandForProvider` from src/shared/agentProvider.ts")
}

/// Port of `autoModeFlagForProvider` (`src/shared/agentProvider.ts:417`).
pub fn auto_mode_flag_for_provider(provider: String) -> Result<String, String> {
    let _ = &provider;
    unimplemented!("port `autoModeFlagForProvider` from src/shared/agentProvider.ts")
}

/// Port of `argsWithAutoModeFlag` (`src/shared/agentProvider.ts:429`).
pub fn args_with_auto_mode_flag(
    args: Vec<String>,
    auto_mode: bool,
    provider: String,
) -> Result<Vec<String>, String> {
    let _ = (&args, &auto_mode, &provider);
    unimplemented!("port `argsWithAutoModeFlag` from src/shared/agentProvider.ts")
}

/// Port of `hasAutoModeStance` (`src/shared/agentProvider.ts:440`).
pub fn has_auto_mode_stance(args: Vec<String>, provider: String) -> Result<bool, String> {
    let _ = (&args, &provider);
    unimplemented!("port `hasAutoModeStance` from src/shared/agentProvider.ts")
}

/// Port of `nonInteractiveEnvForProvider` (`src/shared/agentProvider.ts:449`).
pub fn non_interactive_env_for_provider(provider: String) -> Result<serde_json::Value, String> {
    let _ = &provider;
    unimplemented!("port `nonInteractiveEnvForProvider` from src/shared/agentProvider.ts")
}

/// Port of `commandGroupsForProvider` (`src/shared/agentProvider.ts:454`).
pub fn command_groups_for_provider(provider: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &provider;
    unimplemented!("port `commandGroupsForProvider` from src/shared/agentProvider.ts")
}

/// Port of `installInfoForProvider` (`src/shared/agentProvider.ts:470`).
pub fn install_info_for_provider(
    provider: String,
    platform: Option<String>,
) -> Result<serde_json::Value, String> {
    let _ = (&provider, &platform);
    unimplemented!("port `installInfoForProvider` from src/shared/agentProvider.ts")
}

/// Port of `isDurableRole` (`src/shared/agentRole.ts:12`).
pub fn is_durable_role(text: Option<String>) -> Result<bool, String> {
    let v = text.unwrap_or_default();
    let v = v.trim();
    if v.is_empty() { return Ok(false); }
    let l = v.to_lowercase();
    let standby = l == "standby" || l.strip_prefix("on").is_some_and(|r| r.starts_with(char::is_whitespace) && r.trim_start() == "standby");
    let words = ["idle","awaiting","paused","resumed","working","thinking","archived","starting up","reconnecting","reconnecting…","running the floor","a fresh harness"];
    Ok(!(standby || words.contains(&l.as_str())))
}

/// Port of `preferredAgentRole` (`src/shared/agentRole.ts:23`).
pub fn preferred_agent_role(
    candidate: Option<String>,
    fallback: Option<String>,
    is_god: Option<bool>,
) -> Result<String, String> {
    let incoming = candidate.unwrap_or_default().trim().to_string();
    let existing = fallback.unwrap_or_default().trim().to_string();
    if is_durable_role(Some(incoming.clone()))? { return Ok(incoming); }
    if is_durable_role(Some(existing.clone()))? { return Ok(existing); }
    if !incoming.is_empty() { return Ok(incoming); }
    if !existing.is_empty() { return Ok(existing); }
    Ok(if is_god.unwrap_or(false) { "orchestrator (god)".into() } else { "agent".into() })
}

/// Port of `roleForHiveSpawn` (`src/shared/agentRole.ts:39`).
pub fn role_for_hive_spawn(agent: serde_json::Value) -> Result<Option<String>, String> {
    let _ = &agent;
    unimplemented!("port `roleForHiveSpawn` from src/shared/agentRole.ts")
}

/// Port of `selectBroadcastTargets` (`src/shared/broadcast.ts:36`).
pub fn select_broadcast_targets(
    agents: serde_json::Value,
    from_id: String,
) -> Result<Vec<String>, String> {
    let t = |a: &serde_json::Value, k: &str| a.get(k).is_some_and(|v| !(v.is_null() || v == false || v == 0 || v == ""));
    Ok(agents.as_object().map(|m| m.iter().filter(|(id, a)| !a.is_null() && **id != from_id && !t(a, "isAssistant") && !t(a, "archived")).map(|(id, _)| id.clone()).collect()).unwrap_or_default())
}

/// Port of `codexRemoteAliasPath` (`src/shared/codexRemote.ts:24`).
pub fn codex_remote_alias_path(
    real_home: String,
    agent_id: String,
    temp_root: Option<String>,
) -> Result<String, String> {
    let _ = (&real_home, &agent_id, &temp_root);
    unimplemented!("port `codexRemoteAliasPath` from src/shared/codexRemote.ts")
}

/// Port of `codexRemoteSocketFits` (`src/shared/codexRemote.ts:37`).
pub fn codex_remote_socket_fits(short_home: String) -> Result<bool, String> {
    let _ = &short_home;
    unimplemented!("port `codexRemoteSocketFits` from src/shared/codexRemote.ts")
}

/// Port of `codexRemoteEndpoint` (`src/shared/codexRemote.ts:41`).
pub fn codex_remote_endpoint(short_home: String) -> Result<String, String> {
    let _ = &short_home;
    unimplemented!("port `codexRemoteEndpoint` from src/shared/codexRemote.ts")
}

/// Port of `withCodexRemoteArgs` (`src/shared/codexRemote.ts:46`).
pub fn with_codex_remote_args(args: Vec<String>, endpoint: String) -> Result<Vec<String>, String> {
    let _ = (&args, &endpoint);
    unimplemented!("port `withCodexRemoteArgs` from src/shared/codexRemote.ts")
}

/// Port of `tokenizeCommand` (`src/shared/commandLine.ts:11`).
pub fn tokenize_command(command: String) -> Result<Vec<String>, String> {
    let _ = &command;
    unimplemented!("port `tokenizeCommand` from src/shared/commandLine.ts")
}

/// Port of `planOpFor` (`src/shared/conversation.ts:40`).
pub fn plan_op_for(
    name: String,
    input: serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&name, &input);
    unimplemented!("port `planOpFor` from src/shared/conversation.ts")
}

/// Port of `derivePlan` (`src/shared/conversation.ts:74`).
pub fn derive_plan(entries: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, String> {
    let _ = &entries;
    unimplemented!("port `derivePlan` from src/shared/conversation.ts")
}

/// Port of `summarizeToolInput` (`src/shared/conversation.ts:123`).
pub fn summarize_tool_input(name: String, input: serde_json::Value) -> Result<String, String> {
    let _ = (&name, &input);
    unimplemented!("port `summarizeToolInput` from src/shared/conversation.ts")
}

/// Port of `toolTargets` (`src/shared/conversation.ts:138`).
pub fn tool_targets(name: String, input: serde_json::Value) -> Result<Vec<String>, String> {
    let _ = (&name, &input);
    unimplemented!("port `toolTargets` from src/shared/conversation.ts")
}

/// Port of `cleanUserText` (`src/shared/conversation.ts:211`).
pub fn clean_user_text(raw: String) -> Result<String, String> {
    let _ = &raw;
    unimplemented!("port `cleanUserText` from src/shared/conversation.ts")
}

/// Port of `parseTranscriptRecord` (`src/shared/conversation.ts:242`).
pub fn parse_transcript_record(rec: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let _ = &rec;
    unimplemented!("port `parseTranscriptRecord` from src/shared/conversation.ts")
}

/// Port of `parseTranscriptChunk` (`src/shared/conversation.ts:314`).
pub fn parse_transcript_chunk(text: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &text;
    unimplemented!("port `parseTranscriptChunk` from src/shared/conversation.ts")
}

/// Port of `foldConversation` (`src/shared/conversation.ts:327`).
pub fn fold_conversation(
    prev: Vec<serde_json::Value>,
    items: Vec<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&prev, &items);
    unimplemented!("port `foldConversation` from src/shared/conversation.ts")
}

/// Port of `findAgentMentions` (`src/shared/conversation.ts:350`).
pub fn find_agent_mentions(
    text: String,
    agents: Vec<serde_json::Value>,
    self_id: Option<String>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&text, &agents, &self_id);
    unimplemented!("port `findAgentMentions` from src/shared/conversation.ts")
}

/// Port of `isEffortLevel` (`src/shared/effort.ts:14`).
pub fn is_effort_level(v: serde_json::Value) -> Result<bool, String> {
    let _ = &v;
    unimplemented!("port `isEffortLevel` from src/shared/effort.ts")
}

/// Port of `effortLevelsFor` (`src/shared/effort.ts:19`).
pub fn effort_levels_for(provider: Option<String>) -> Result<Vec<serde_json::Value>, String> {
    let _ = &provider;
    unimplemented!("port `effortLevelsFor` from src/shared/effort.ts")
}

/// Port of `effortFor` (`src/shared/effort.ts:27`).
pub fn effort_for(
    provider: Option<String>,
    effort: Option<serde_json::Value>,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&provider, &effort);
    unimplemented!("port `effortFor` from src/shared/effort.ts")
}

/// Port of `effortArg` (`src/shared/effort.ts:35`).
pub fn effort_arg(
    provider: Option<String>,
    effort: Option<serde_json::Value>,
) -> Result<String, String> {
    let _ = (&provider, &effort);
    unimplemented!("port `effortArg` from src/shared/effort.ts")
}

/// Port of `classifyEngineAvailability` (`src/shared/engineAvailability.ts:38`).
pub fn classify_engine_availability(
    statuses: Option<Vec<serde_json::Value>>,
    provider: String,
) -> Result<serde_json::Value, String> {
    let _ = (&statuses, &provider);
    unimplemented!("port `classifyEngineAvailability` from src/shared/engineAvailability.ts")
}

/// Port of `engineBlocksOnboarding` (`src/shared/engineAvailability.ts:56`).
pub fn engine_blocks_onboarding(a: serde_json::Value) -> Result<bool, String> {
    let _ = &a;
    unimplemented!("port `engineBlocksOnboarding` from src/shared/engineAvailability.ts")
}

/// Port of `engineAvailabilityBadge` (`src/shared/engineAvailability.ts:61`).
pub fn engine_availability_badge(a: serde_json::Value) -> Result<Option<String>, String> {
    let _ = &a;
    unimplemented!("port `engineAvailabilityBadge` from src/shared/engineAvailability.ts")
}

/// Port of `engineAvailabilityMessage` (`src/shared/engineAvailability.ts:73`).
pub fn engine_availability_message(
    a: serde_json::Value,
    label: String,
) -> Result<Option<String>, String> {
    let _ = (&a, &label);
    unimplemented!("port `engineAvailabilityMessage` from src/shared/engineAvailability.ts")
}

/// Port of `formatBytes` (`src/shared/formatBytes.ts:4`).
pub fn format_bytes(n: f64) -> Result<String, String> {
    let _ = &n;
    unimplemented!("port `formatBytes` from src/shared/formatBytes.ts")
}

/// Port of `resolveGodName` (`src/shared/godIdentity.ts:17`).
pub fn resolve_god_name(persisted_name: Option<String>) -> Result<String, String> {
    let t = persisted_name.map(|s| s.trim().to_string()).unwrap_or_default();
    Ok(if t.is_empty() { "Durin".into() } else { t })
}

/// Port of `isSafeRelPath` (`src/shared/hire.ts:184`).
pub fn is_safe_rel_path(p: String) -> Result<bool, String> {
    let _ = &p;
    unimplemented!("port `isSafeRelPath` from src/shared/hire.ts")
}

/// Port of `validateHireManifest` (`src/shared/hire.ts:206`).
pub fn validate_hire_manifest(raw: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &raw;
    unimplemented!("port `validateHireManifest` from src/shared/hire.ts")
}

/// Port of `enqueueHires` (`src/shared/hireQueue.ts:16`).
pub fn enqueue_hires(
    queue: serde_json::Value,
    incoming: Vec<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let _ = (&queue, &incoming);
    unimplemented!("port `enqueueHires` from src/shared/hireQueue.ts")
}

/// Port of `finishCurrentHire` (`src/shared/hireQueue.ts:29`).
pub fn finish_current_hire(queue: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &queue;
    unimplemented!("port `finishCurrentHire` from src/shared/hireQueue.ts")
}

/// Port of `clearHireQueue` (`src/shared/hireQueue.ts:36`).
pub fn clear_hire_queue(_queue: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &_queue;
    unimplemented!("port `clearHireQueue` from src/shared/hireQueue.ts")
}

/// Port of `hireQueueProgress` (`src/shared/hireQueue.ts:40`).
pub fn hire_queue_progress(queue: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &queue;
    unimplemented!("port `hireQueueProgress` from src/shared/hireQueue.ts")
}

/// Port of `inboxNudgeText` (`src/shared/hiveNudge.ts:44`).
pub fn inbox_nudge_text(ids: Vec<String>) -> Result<String, String> {
    let _ = &ids;
    unimplemented!("port `inboxNudgeText` from src/shared/hiveNudge.ts")
}

/// Port of `isInboxNudge` (`src/shared/hiveNudge.ts:56`).
pub fn is_inbox_nudge(text: String) -> Result<bool, String> {
    let _ = &text;
    unimplemented!("port `isInboxNudge` from src/shared/hiveNudge.ts")
}

/// Port of `parseInboxNudge` (`src/shared/hiveNudge.ts:66`).
pub fn parse_inbox_nudge(text: String) -> Result<Option<Vec<String>>, String> {
    let _ = &text;
    unimplemented!("port `parseInboxNudge` from src/shared/hiveNudge.ts")
}

/// Port of `validateHookEvent` (`src/shared/hookEvents.ts:15`).
pub fn validate_hook_event(value: serde_json::Value) -> Result<bool, String> {
    let _ = &value;
    unimplemented!("port `validateHookEvent` from src/shared/hookEvents.ts")
}

/// Port of `extensionOf` (`src/shared/imageTypes.ts:44`).
pub fn extension_of(p: String) -> Result<String, String> {
    let _ = &p;
    unimplemented!("port `extensionOf` from src/shared/imageTypes.ts")
}

/// Port of `imageMimeForPath` (`src/shared/imageTypes.ts:54`).
pub fn image_mime_for_path(p: String) -> Result<Option<String>, String> {
    let _ = &p;
    unimplemented!("port `imageMimeForPath` from src/shared/imageTypes.ts")
}

/// Port of `isImagePath` (`src/shared/imageTypes.ts:59`).
pub fn is_image_path(p: String) -> Result<bool, String> {
    let _ = &p;
    unimplemented!("port `isImagePath` from src/shared/imageTypes.ts")
}

/// Port of `isSvgPath` (`src/shared/imageTypes.ts:70`).
pub fn is_svg_path(p: String) -> Result<bool, String> {
    let _ = &p;
    unimplemented!("port `isSvgPath` from src/shared/imageTypes.ts")
}

/// Port of `formatImageBytes` (`src/shared/imageTypes.ts:75`).
pub fn format_image_bytes(n: f64) -> Result<String, String> {
    let _ = &n;
    unimplemented!("port `formatImageBytes` from src/shared/imageTypes.ts")
}

/// Port of `isComposingKey` (`src/shared/imeGuard.ts:42`).
pub fn is_composing_key(e: Option<serde_json::Value>) -> Result<bool, String> {
    let _ = &e;
    unimplemented!("port `isComposingKey` from src/shared/imeGuard.ts")
}

/// Port of `mcpCatalogEntry` (`src/shared/mcpCatalog.ts:156`).
pub fn mcp_catalog_entry(id: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &id;
    unimplemented!("port `mcpCatalogEntry` from src/shared/mcpCatalog.ts")
}

/// Port of `isSafeReadonlyMcp` (`src/shared/mcpCatalog.ts:162`).
pub fn is_safe_readonly_mcp(id: String) -> Result<bool, String> {
    let _ = &id;
    unimplemented!("port `isSafeReadonlyMcp` from src/shared/mcpCatalog.ts")
}

/// Port of `defaultMcpDefaults` (`src/shared/mcpCatalog.ts:168`).
pub fn default_mcp_defaults() -> Result<serde_json::Value, String> {
    unimplemented!("port `defaultMcpDefaults` from src/shared/mcpCatalog.ts")
}

/// Port of `parseModelCatalog` (`src/shared/modelCatalogPayload.ts:120`).
pub fn parse_model_catalog(raw: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &raw;
    unimplemented!("port `parseModelCatalog` from src/shared/modelCatalogPayload.ts")
}

/// Port of `contextCommandsForProvider` (`src/shared/providerAutomation.ts:87`).
pub fn context_commands_for_provider(provider: String) -> Result<serde_json::Value, String> {
    let _ = &provider;
    unimplemented!("port `contextCommandsForProvider` from src/shared/providerAutomation.ts")
}

/// Port of `compactionCommandForProvider` (`src/shared/providerAutomation.ts:98`).
pub fn compaction_command_for_provider(
    provider: String,
    message: Option<String>,
) -> Result<Option<String>, String> {
    let _ = (&provider, &message);
    unimplemented!("port `compactionCommandForProvider` from src/shared/providerAutomation.ts")
}

/// Port of `isCompactionCommand` (`src/shared/providerAutomation.ts:128`).
pub fn is_compaction_command(text: String) -> Result<bool, String> {
    let _ = &text;
    unimplemented!("port `isCompactionCommand` from src/shared/providerAutomation.ts")
}

/// Port of `clearCommandForProvider` (`src/shared/providerAutomation.ts:142`).
pub fn clear_command_for_provider(
    provider: String,
    message: Option<String>,
) -> Result<Option<String>, String> {
    let _ = (&provider, &message);
    unimplemented!("port `clearCommandForProvider` from src/shared/providerAutomation.ts")
}

/// Port of `remoteControlCommandForProvider` (`src/shared/providerAutomation.ts:152`).
pub fn remote_control_command_for_provider(
    provider: String,
    session_name: Option<String>,
) -> Result<Option<String>, String> {
    let _ = (&provider, &session_name);
    unimplemented!("port `remoteControlCommandForProvider` from src/shared/providerAutomation.ts")
}

/// Port of `terminalReadySettleMs` (`src/shared/providerAutomation.ts:162`).
pub fn terminal_ready_settle_ms(provider: String) -> Result<f64, String> {
    let _ = &provider;
    unimplemented!("port `terminalReadySettleMs` from src/shared/providerAutomation.ts")
}

/// Port of `terminalReadyToReceive` (`src/shared/providerAutomation.ts:179`).
pub fn terminal_ready_to_receive(
    has_output: Option<bool>,
    elapsed_ms: f64,
    provider: String,
) -> Result<bool, String> {
    let _ = (&has_output, &elapsed_ms, &provider);
    unimplemented!("port `terminalReadyToReceive` from src/shared/providerAutomation.ts")
}

/// Port of `ptyIdFor` (`src/shared/ptyIds.ts:5`).
pub fn pty_id_for(key: String, agent_id: String) -> Result<String, String> {
    let _ = (&key, &agent_id);
    unimplemented!("port `ptyIdFor` from src/shared/ptyIds.ts")
}

/// Port of `isPtyIdOfHive` (`src/shared/ptyIds.ts:10`).
pub fn is_pty_id_of_hive(id: String, key: String) -> Result<bool, String> {
    let _ = (&id, &key);
    unimplemented!("port `isPtyIdOfHive` from src/shared/ptyIds.ts")
}

/// Port of `godPtyIdFor` (`src/shared/ptyIds.ts:15`).
pub fn god_pty_id_for(key: String) -> Result<String, String> {
    let _ = &key;
    unimplemented!("port `godPtyIdFor` from src/shared/ptyIds.ts")
}

/// Port of `isGodPtyId` (`src/shared/ptyIds.ts:22`).
pub fn is_god_pty_id(id: String) -> Result<bool, String> {
    let _ = &id;
    unimplemented!("port `isGodPtyId` from src/shared/ptyIds.ts")
}

/// Port of `parseVersion` (`src/shared/semver.ts:2`).
pub fn parse_version(v: String) -> Result<Option<serde_json::Value>, String> {
    let _ = &v;
    unimplemented!("port `parseVersion` from src/shared/semver.ts")
}

/// Port of `isNewer` (`src/shared/semver.ts:9`).
pub fn is_newer(candidate: String, current: String) -> Result<bool, String> {
    let _ = (&candidate, &current);
    unimplemented!("port `isNewer` from src/shared/semver.ts")
}

/// Port of `tabLabel` (`src/shared/tabs.ts:8`).
pub fn tab_label(repo_root: Option<String>) -> Result<String, String> {
    let _ = &repo_root;
    unimplemented!("port `tabLabel` from src/shared/tabs.ts")
}

/// Port of `isOutside` (`src/shared/tabs.ts:15`).
pub fn is_outside(p: serde_json::Value, b: serde_json::Value) -> Result<bool, String> {
    let _ = (&p, &b);
    unimplemented!("port `isOutside` from src/shared/tabs.ts")
}

/// Port of `mergeTaskLedger` (`src/shared/taskLedger.ts:53`).
pub fn merge_task_ledger(
    existing: serde_json::Value,
    incoming: serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let id_of = |v: &serde_json::Value| v.as_object().and_then(|o| o.get("id")).and_then(|i| i.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    let mut by: std::collections::HashMap<String, serde_json::Value> = Default::default();
    for e in existing.as_array().cloned().unwrap_or_default() { if let Some(id) = id_of(&e) { by.entry(id).or_insert(e); } }
    Ok(incoming.as_array().cloned().unwrap_or_default().into_iter().map(|e| {
        let Some(id) = id_of(&e) else { return e };
        match by.get(&id).and_then(|p| p.as_object()) { Some(p) => { let mut m = p.clone(); for (k, v) in e.as_object().cloned().unwrap_or_default() { m.insert(k, v); } serde_json::Value::Object(m) } None => e }
    }).collect())
}

/// Port of `patchTaskInLedger` (`src/shared/taskLedger.ts:80`).
pub fn patch_task_in_ledger(
    raw_tasks: serde_json::Value,
    id: String,
    patch: serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&raw_tasks, &id, &patch);
    unimplemented!("port `patchTaskInLedger` from src/shared/taskLedger.ts")
}

/// Port of `buildTeamPrompt` (`src/shared/teamPrompt.ts:101`).
pub fn build_team_prompt(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `buildTeamPrompt` from src/shared/teamPrompt.ts")
}

/// Port of `buildAgentDraftPrompt` (`src/shared/teamPrompt.ts:167`).
pub fn build_agent_draft_prompt(input: serde_json::Value) -> Result<String, String> {
    let _ = &input;
    unimplemented!("port `buildAgentDraftPrompt` from src/shared/teamPrompt.ts")
}

/// Port of `parseTeamResponse` (`src/shared/teamPrompt.ts:224`).
pub fn parse_team_response(text: String) -> Result<serde_json::Value, String> {
    let _ = &text;
    unimplemented!("port `parseTeamResponse` from src/shared/teamPrompt.ts")
}

/// Port of `detectTerminalMenu` (`src/shared/terminalMenu.ts:51`).
pub fn detect_terminal_menu(screen: Vec<String>) -> Result<Option<serde_json::Value>, String> {
    let _ = &screen;
    unimplemented!("port `detectTerminalMenu` from src/shared/terminalMenu.ts")
}

/// Port of `menuKeystrokes` (`src/shared/terminalMenu.ts:113`).
pub fn menu_keystrokes(menu: serde_json::Value, target: f64) -> Result<Vec<String>, String> {
    let _ = (&menu, &target);
    unimplemented!("port `menuKeystrokes` from src/shared/terminalMenu.ts")
}

/// Port of `stripUrlToken` (`src/shared/terminalPaths.ts:134`).
pub fn strip_url_token(raw: String) -> Result<String, String> {
    let _ = &raw;
    unimplemented!("port `stripUrlToken` from src/shared/terminalPaths.ts")
}

/// Port of `terminalLinkSpans` (`src/shared/terminalPaths.ts:171`).
pub fn terminal_link_spans(text: String) -> Result<Vec<serde_json::Value>, String> {
    let _ = &text;
    unimplemented!("port `terminalLinkSpans` from src/shared/terminalPaths.ts")
}

/// Port of `stripPathToken` (`src/shared/terminalPaths.ts:198`).
pub fn strip_path_token(raw: String) -> Result<String, String> {
    let _ = &raw;
    unimplemented!("port `stripPathToken` from src/shared/terminalPaths.ts")
}

/// Port of `isPathToken` (`src/shared/terminalPaths.ts:214`).
pub fn is_path_token(token: String) -> Result<bool, String> {
    let _ = &token;
    unimplemented!("port `isPathToken` from src/shared/terminalPaths.ts")
}

/// Port of `classifyPathToken` (`src/shared/terminalPaths.ts:231`).
pub fn classify_path_token(token: String) -> Result<String, String> {
    let _ = &token;
    unimplemented!("port `classifyPathToken` from src/shared/terminalPaths.ts")
}

/// Port of `resolveTerminalTheme` (`src/shared/terminalTheme.ts:10`).
pub fn resolve_terminal_theme(configured: serde_json::Value) -> Result<String, String> {
    let _ = &configured;
    unimplemented!("port `resolveTerminalTheme` from src/shared/terminalTheme.ts")
}

/// Port of `toolCatalog` (`src/shared/toolCatalog.ts:74`).
pub fn tool_catalog() -> Result<Vec<serde_json::Value>, String> {
    unimplemented!("port `toolCatalog` from src/shared/toolCatalog.ts")
}

/// Port of `setupPrompt` (`src/shared/toolCatalog.ts:113`).
pub fn setup_prompt(missing: Vec<serde_json::Value>) -> Result<String, String> {
    let _ = &missing;
    unimplemented!("port `setupPrompt` from src/shared/toolCatalog.ts")
}

/// Port of `normalizeWeekly` (`src/shared/weeklySchedule.ts:53`).
pub fn normalize_weekly(w: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let _ = &w;
    unimplemented!("port `normalizeWeekly` from src/shared/weeklySchedule.ts")
}

/// Port of `formatMinute` (`src/shared/weeklySchedule.ts:68`).
pub fn format_minute(minute: f64) -> Result<String, String> {
    let _ = &minute;
    unimplemented!("port `formatMinute` from src/shared/weeklySchedule.ts")
}

/// Port of `formatWeekly` (`src/shared/weeklySchedule.ts:75`).
pub fn format_weekly(w: serde_json::Value) -> Result<String, String> {
    let _ = &w;
    unimplemented!("port `formatWeekly` from src/shared/weeklySchedule.ts")
}

/// Port of `nextWeeklyFireMs` (`src/shared/weeklySchedule.ts:98`).
pub fn next_weekly_fire_ms(w: serde_json::Value, now_ms: f64) -> Result<Option<f64>, String> {
    let _ = (&w, &now_ms);
    unimplemented!("port `nextWeeklyFireMs` from src/shared/weeklySchedule.ts")
}

/// Port of `previousWeeklyFireMs` (`src/shared/weeklySchedule.ts:113`).
pub fn previous_weekly_fire_ms(w: serde_json::Value, now_ms: f64) -> Result<Option<f64>, String> {
    let _ = (&w, &now_ms);
    unimplemented!("port `previousWeeklyFireMs` from src/shared/weeklySchedule.ts")
}

/// Port of `weeklyDelayMs` (`src/shared/weeklySchedule.ts:136`).
pub fn weekly_delay_ms(
    w: serde_json::Value,
    now_ms: f64,
    last_fired_at: Option<f64>,
) -> Result<Option<f64>, String> {
    let _ = (&w, &now_ms, &last_fired_at);
    unimplemented!("port `weeklyDelayMs` from src/shared/weeklySchedule.ts")
}
