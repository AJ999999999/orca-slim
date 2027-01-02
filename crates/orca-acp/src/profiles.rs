use orca_protocol::{AgentKind, PermissionMode};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteeringMode {
    Inject,
    Queue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionsDelivery {
    EachStart,
    SessionInit,
}

#[derive(Debug, Clone)]
pub struct AcpProviderProfile {
    pub agent: AgentKind,
    pub binary: &'static str,
    pub base_args: &'static [&'static str],
    pub steering: SteeringMode,
    pub instructions_delivery: InstructionsDelivery,
    pub extra_scrub_keys: &'static [&'static str],
    pub compaction_custom_instructions: bool,
    pub compaction_usage_is_stale: bool,
}

impl AcpProviderProfile {
    pub fn build_spawn_args(
        &self,
        permission_mode: PermissionMode,
        additional_dirs: &[PathBuf],
    ) -> Vec<String> {
        self.build_spawn_args_for_role(permission_mode, additional_dirs, false)
    }

    pub fn build_spawn_args_for_role(
        &self,
        permission_mode: PermissionMode,
        additional_dirs: &[PathBuf],
        isolate_critic: bool,
    ) -> Vec<String> {
        self.build_spawn_args_for_options(permission_mode, additional_dirs, isolate_critic, &[])
    }

    pub fn build_spawn_args_for_options(
        &self,
        permission_mode: PermissionMode,
        additional_dirs: &[PathBuf],
        isolate_critic: bool,
        available_tools: &[String],
    ) -> Vec<String> {
        self.build_spawn_args_for_options_isolated(
            permission_mode,
            additional_dirs,
            isolate_critic,
            false,
            available_tools,
        )
    }

    pub fn build_spawn_args_for_options_isolated(
        &self,
        permission_mode: PermissionMode,
        additional_dirs: &[PathBuf],
        isolate_critic: bool,
        isolate_first_mate: bool,
        available_tools: &[String],
    ) -> Vec<String> {
        let mut args: Vec<String> = self.base_args.iter().map(|s| (*s).to_string()).collect();
        if self.agent == AgentKind::Copilot && (isolate_critic || isolate_first_mate) {
            // Keep Copilot's global v7 craft kernel ON for lead/worker/ea; isolate stateless Critic & First Mate.
            args.push("--no-custom-instructions".into());
        }
        if self.agent == AgentKind::Copilot && isolate_first_mate {
            args.push("--disable-builtin-mcps".into());
            args.push("--disable-mcp-server".into());
            args.push("orca-memory".into());
            args.push("--trust-folder".into());
            args.push("--excluded-tools".into());
            for tool in [
                "shell",
                "write",
                "edit",
                "create",
                "delete",
                "view",
                "grep",
                "glob",
                "web_fetch",
                "web_search",
                "task",
                "agent",
                "powershell",
                "bash",
                "run_program",
                "memory",
            ] {
                args.push(tool.into());
            }
            for deny in ["shell", "write", "url", "memory"] {
                args.push("--deny-tool".into());
                args.push(deny.into());
            }
        } else if self.agent == AgentKind::Copilot {
            let scoped: Vec<&str> = available_tools
                .iter()
                .map(String::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if !scoped.is_empty() {
                args.push("--available-tools".into());
                for tool in scoped {
                    args.push(tool.to_string());
                }
            }
        }
        if self.agent == AgentKind::Antigravity && permission_mode == PermissionMode::FullAccess {
            args.push("--yolo".into());
        }
        for dir in additional_dirs {
            args.push("--add-dir".into());
            args.push(dir.to_string_lossy().into_owned());
        }
        args
    }

    pub fn extra_spawn_env(&self, skill_dirs: &[PathBuf]) -> BTreeMap<String, String> {
        self.extra_spawn_env_for_role(skill_dirs, false)
    }

    pub fn extra_spawn_env_for_role(
        &self,
        skill_dirs: &[PathBuf],
        isolate_critic: bool,
    ) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        match self.agent {
            AgentKind::Copilot => {
                if isolate_critic {
                    env.insert("COPILOT_PLUGIN_DIR_ONLY".into(), "true".into());
                } else {
                    let safe_dirs: Vec<String> = skill_dirs
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty() && !s.contains(','))
                        .collect();
                    if !safe_dirs.is_empty() {
                        env.insert("COPILOT_SKILLS_DIRS".into(), safe_dirs.join(","));
                    }
                }
            }
            AgentKind::Antigravity => {
                env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into());
            }
        }
        env
    }

    pub fn permission_config_option(&self, mode: PermissionMode) -> Option<(&'static str, &'static str)> {
        match self.agent {
            AgentKind::Copilot => {
                let val = match mode {
                    PermissionMode::Ask => "off",
                    PermissionMode::AcceptEdits | PermissionMode::Auto => "auto",
                    PermissionMode::FullAccess => "on",
                };
                Some(("allow_all", val))
            }
            AgentKind::Antigravity => {
                let val = match mode {
                    PermissionMode::Ask => "ask",
                    PermissionMode::AcceptEdits => "accept-edits",
                    PermissionMode::Auto | PermissionMode::FullAccess => "auto",
                };
                Some(("permission_mode", val))
            }
        }
    }

    /// Antigravity prefixes subagent `toolCallId`s with `<childUuid>:`.
    pub fn extract_child_agent_id(&self, tool_call_id: &str) -> Option<String> {
        if self.agent == AgentKind::Antigravity {
            let (prefix, _rest) = tool_call_id.split_once(':')?;
            if prefix.len() >= 8 {
                return Some(prefix.to_string());
            }
        }
        None
    }
}

pub fn copilot_readonly_tools(include_programmatic: bool) -> Vec<String> {
    let mut tools = vec![
        "view".to_string(),
        "grep".to_string(),
        "glob".to_string(),
        "web_fetch".to_string(),
    ];
    if include_programmatic {
        tools.push("run_program".to_string());
    }
    tools
}

/// Hard read-only tool profile for `@ea` / `/ask` workers — excludes `web_fetch`
/// and all write/shell tools so read-only tasks cannot exfiltrate data or mutate repos.
pub fn copilot_strict_readonly_tools(include_programmatic: bool) -> Vec<String> {
    let mut tools = vec![
        "view".to_string(),
        "grep".to_string(),
        "glob".to_string(),
    ];
    if include_programmatic {
        tools.push("run_program".to_string());
    }
    tools
}

pub fn profile_for(agent: AgentKind) -> AcpProviderProfile {
    match agent {
        AgentKind::Copilot => AcpProviderProfile {
            agent: AgentKind::Copilot,
            binary: "copilot",
            base_args: &["--acp"],
            steering: SteeringMode::Queue,
            instructions_delivery: InstructionsDelivery::EachStart,
            extra_scrub_keys: &[
                "COPILOT_ALLOW_ALL",
                "COPILOT_ASSISTED_APPROVAL",
                "COPILOT_SKILLS_DIRS",
                "COPILOT_PLUGIN_DIR_ONLY",
            ],
            compaction_custom_instructions: true,
            compaction_usage_is_stale: false,
        },
        AgentKind::Antigravity => AcpProviderProfile {
            agent: AgentKind::Antigravity,
            binary: "agy",
            base_args: &["acp"],
            steering: SteeringMode::Inject,
            instructions_delivery: InstructionsDelivery::SessionInit,
            extra_scrub_keys: &[],
            compaction_custom_instructions: false,
            compaction_usage_is_stale: true,
        },
    }
}
