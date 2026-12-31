use std::process::ExitCode;
use std::str::FromStr;
use std::time::Duration;
use wallpaper_core::{PerformanceProfile, WallpaperId};
use wallpaper_protocol::client::IpcClient;
use wallpaper_protocol::{Command, RequestEnvelope, Response};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Status,
    Next,
    Pause {
        monitor: Option<String>,
    },
    Resume {
        monitor: Option<String>,
    },
    Mute {
        muted: bool,
        monitor: Option<String>,
    },
    SetProfile {
        profile: PerformanceProfile,
    },
    ApplyLayout {
        target: String,
    },
    SetWallpaper {
        wallpaper_id: WallpaperId,
        monitor: Option<String>,
    },
    ExportDiagnostics {
        output_path: String,
    },
    Restore,
    Help,
}

pub fn usage() -> &'static str {
    "Usage: wallpaper-cli <command> [args]\n\n\
     Commands:\n  \
       status                              Show daemon and player status\n  \
       next                                Switch to the next ready wallpaper\n  \
       pause [monitor]                     Pause playback (all or one monitor)\n  \
       resume [monitor]                    Resume playback (all or one monitor)\n  \
       mute <on|off> [monitor]             Mute or unmute audio\n  \
       set-profile <eco|balanced|performance|custom>\n                                      \
                                           Set performance profile\n  \
       apply-layout <id-or-name>           Apply a saved monitor layout profile\n  \
       set-wallpaper <uuid> [monitor]      Apply a wallpaper by UUID\n  \
       export-diagnostics <output.zip>     Export diagnostics bundle\n  \
       restore | --restore                 Emergency restore desktop icons & Windows taskbar"
}

pub fn parse_cli_args<I, S>(args: I) -> Result<CliCommand, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let Some((subcommand, rest)) = items.split_first() else {
        return Err(format!("Missing command.\n\n{}", usage()));
    };

    match subcommand.as_str() {
        "-h" | "--help" | "help" => Ok(CliCommand::Help),
        "status" => {
            expect_no_args("status", rest)?;
            Ok(CliCommand::Status)
        }
        "next" => {
            expect_no_args("next", rest)?;
            Ok(CliCommand::Next)
        }
        "pause" => Ok(CliCommand::Pause {
            monitor: parse_optional_single("pause", rest)?,
        }),
        "resume" => Ok(CliCommand::Resume {
            monitor: parse_optional_single("resume", rest)?,
        }),
        "mute" => {
            let (state, rest) = rest
                .split_first()
                .ok_or_else(|| "mute requires <on|off>".to_string())?;
            let muted = match state.trim().to_ascii_lowercase().as_str() {
                "on" => true,
                "off" => false,
                _ => {
                    return Err(format!(
                        "Invalid mute state '{state}': expected 'on' or 'off'"
                    ))
                }
            };
            let monitor = parse_optional_single("mute", rest)?;
            Ok(CliCommand::Mute { muted, monitor })
        }
        "set-profile" => {
            let arg = parse_required_single("set-profile", rest)?;
            let profile = PerformanceProfile::parse(&arg).ok_or_else(|| {
                format!("Invalid profile '{arg}': expected eco, balanced, performance, or custom")
            })?;
            Ok(CliCommand::SetProfile { profile })
        }
        "apply-layout" => {
            let target = parse_required_single("apply-layout", rest)?;
            Ok(CliCommand::ApplyLayout { target })
        }
        "set-wallpaper" => {
            let (uuid_str, rest) = rest
                .split_first()
                .ok_or_else(|| "set-wallpaper requires <uuid>".to_string())?;
            let wallpaper_id = WallpaperId::from_str(uuid_str.trim())
                .map_err(|err| format!("Invalid wallpaper UUID '{uuid_str}': {err}"))?;
            let monitor = parse_optional_single("set-wallpaper", rest)?;
            Ok(CliCommand::SetWallpaper {
                wallpaper_id,
                monitor,
            })
        }
        "export-diagnostics" => {
            let output_path = parse_required_single("export-diagnostics", rest)?;
            Ok(CliCommand::ExportDiagnostics { output_path })
        }
        "restore" | "--restore" => {
            expect_no_args("restore", rest)?;
            Ok(CliCommand::Restore)
        }
        other => Err(format!("Unknown command '{other}'.\n\n{}", usage())),
    }
}

fn expect_no_args(cmd: &str, rest: &[String]) -> Result<(), String> {
    if rest.is_empty() {
        Ok(())
    } else {
        Err(format!("'{cmd}' does not accept arguments"))
    }
}

fn parse_optional_single(cmd: &str, rest: &[String]) -> Result<Option<String>, String> {
    match rest {
        [] => Ok(None),
        [arg] if !arg.trim().is_empty() => Ok(Some(arg.clone())),
        [_] => Err(format!("'{cmd}' monitor argument cannot be empty")),
        _ => Err(format!("Too many arguments for '{cmd}'")),
    }
}

fn parse_required_single(cmd: &str, rest: &[String]) -> Result<String, String> {
    match rest {
        [arg] if !arg.trim().is_empty() => Ok(arg.clone()),
        [_] => Err(format!("'{cmd}' argument cannot be empty")),
        [] => Err(format!("'{cmd}' requires an argument")),
        _ => Err(format!("Too many arguments for '{cmd}'")),
    }
}

async fn send_command(client: &mut IpcClient, command: Command) -> Result<Response, String> {
    let envelope = RequestEnvelope::new(command);
    let response = client
        .request(&envelope)
        .await
        .map_err(|err| format!("IPC request failed: {err}"))?;
    match response.result {
        Response::Error { code, message } => Err(format!("Daemon error ({code:?}): {message}")),
        other => Ok(other),
    }
}

async fn run_command(cmd: CliCommand) -> Result<String, String> {
    if matches!(cmd, CliCommand::Help) {
        return Ok(usage().to_string());
    }

    let mut client = IpcClient::connect_with_retry(3, Duration::from_millis(100))
        .await
        .map_err(|err| format!("Failed to connect to wallpaper daemon: {err}"))?;

    match cmd {
        CliCommand::Help => Ok(usage().to_string()),
        CliCommand::Status => {
            let resp = send_command(&mut client, Command::GetDashboardSnapshot).await?;
            let Response::DashboardSnapshot(snapshot) = resp else {
                return Err("Unexpected response for status".into());
            };
            let summary = serde_json::json!({
                "profile": snapshot.profile,
                "monitors": snapshot.monitors.len(),
                "wallpapers": snapshot.wallpapers.len(),
                "players": snapshot.players,
                "active_playlist_id": snapshot.active_playlist_id,
                "health_issue_count": snapshot.health_issue_count,
            });
            serde_json::to_string_pretty(&summary)
                .map_err(|err| format!("Failed to format status: {err}"))
        }
        CliCommand::Next => {
            let resp = send_command(&mut client, Command::GetDashboardSnapshot).await?;
            let Response::DashboardSnapshot(snapshot) = resp else {
                return Err("Unexpected response while fetching wallpapers".into());
            };
            let ready: Vec<_> = snapshot
                .wallpapers
                .iter()
                .filter(|w| w.metadata.is_ready())
                .collect();
            if ready.is_empty() {
                return Err("No ready wallpapers in library".into());
            }
            let current_source = snapshot.players.iter().find_map(|p| p.source.as_deref());
            let next_idx = current_source
                .and_then(|src| ready.iter().position(|w| w.source() == src))
                .map(|idx| (idx + 1) % ready.len())
                .unwrap_or(0);
            let next_wp = ready[next_idx];
            let title = next_wp.title().to_string();
            send_command(
                &mut client,
                Command::ApplyWallpaper {
                    wallpaper_id: next_wp.id,
                    monitor: None,
                },
            )
            .await?;
            Ok(format!(
                "Switched to wallpaper '{}' ({})",
                title, next_wp.id
            ))
        }
        CliCommand::Pause { monitor } => {
            send_command(&mut client, Command::Pause { monitor }).await?;
            Ok("Playback paused".into())
        }
        CliCommand::Resume { monitor } => {
            send_command(&mut client, Command::Resume { monitor }).await?;
            Ok("Playback resumed".into())
        }
        CliCommand::Mute { muted, monitor } => {
            send_command(&mut client, Command::SetMute { monitor, muted }).await?;
            Ok(if muted {
                "Audio muted"
            } else {
                "Audio unmuted"
            }
            .into())
        }
        CliCommand::SetProfile { profile } => {
            send_command(&mut client, Command::SetProfile { profile }).await?;
            Ok(format!("Profile set to {profile:?}"))
        }
        CliCommand::ApplyLayout { target } => {
            let resp = send_command(&mut client, Command::GetLayoutProfiles).await?;
            let Response::LayoutProfiles(profiles) = resp else {
                return Err("Unexpected response while listing layout profiles".into());
            };
            let matched = profiles
                .iter()
                .find(|p| p.id == target)
                .or_else(|| profiles.iter().find(|p| p.name == target))
                .or_else(|| {
                    profiles
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(&target))
                })
                .ok_or_else(|| format!("Layout profile '{target}' not found"))?;
            let id = matched.id.clone();
            let name = matched.name.clone();
            send_command(&mut client, Command::ApplyLayoutProfile { id }).await?;
            Ok(format!("Applied layout profile '{name}'"))
        }
        CliCommand::SetWallpaper {
            wallpaper_id,
            monitor,
        } => {
            send_command(
                &mut client,
                Command::ApplyWallpaper {
                    wallpaper_id,
                    monitor,
                },
            )
            .await?;
            Ok(format!("Applied wallpaper {wallpaper_id}"))
        }
        CliCommand::ExportDiagnostics { output_path } => {
            let resp = send_command(
                &mut client,
                Command::ExportDiagnosticsBundle { output_path },
            )
            .await?;
            match resp {
                Response::DiagnosticsExported { path, bytes } => Ok(format!(
                    "Exported diagnostics bundle to {path} ({bytes} bytes)"
                )),
                _ => Ok("Diagnostics export requested".into()),
            }
        }
        CliCommand::Restore => unreachable!("handled offline without daemon"),
    }
}

fn main() -> ExitCode {
    let cmd = match parse_cli_args(std::env::args().skip(1)) {
        Ok(cmd) => cmd,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };

    if matches!(cmd, CliCommand::Restore) {
        let icon_res = wallpaper_windows::set_desktop_icons_hidden(false);
        wallpaper_windows::set_windows_taskbar_hidden(false);
        match icon_res {
            Ok(()) => {
                println!("Restored desktop icons and Windows taskbar.");
                return ExitCode::SUCCESS;
            }
            Err(e) => {
                eprintln!("Restored Windows taskbar; desktop icon restore reported: {e}");
                return ExitCode::from(1);
            }
        }
    }

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("Failed to initialize async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };

    match runtime.block_on(run_command(cmd)) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_valid_subcommands() {
        assert_eq!(parse_cli_args(["status"]).unwrap(), CliCommand::Status);
        assert_eq!(parse_cli_args(["next"]).unwrap(), CliCommand::Next);
        assert_eq!(
            parse_cli_args(["pause"]).unwrap(),
            CliCommand::Pause { monitor: None }
        );
        assert_eq!(
            parse_cli_args(["pause", r"\\.\DISPLAY1"]).unwrap(),
            CliCommand::Pause {
                monitor: Some(r"\\.\DISPLAY1".into())
            }
        );
        assert_eq!(
            parse_cli_args(["resume"]).unwrap(),
            CliCommand::Resume { monitor: None }
        );
        assert_eq!(
            parse_cli_args(["resume", "DISPLAY2"]).unwrap(),
            CliCommand::Resume {
                monitor: Some("DISPLAY2".into())
            }
        );
        assert_eq!(
            parse_cli_args(["mute", "on"]).unwrap(),
            CliCommand::Mute {
                muted: true,
                monitor: None
            }
        );
        assert_eq!(
            parse_cli_args(["mute", "OFF", "DISPLAY1"]).unwrap(),
            CliCommand::Mute {
                muted: false,
                monitor: Some("DISPLAY1".into())
            }
        );
        assert_eq!(
            parse_cli_args(["set-profile", "eco"]).unwrap(),
            CliCommand::SetProfile {
                profile: PerformanceProfile::Eco
            }
        );
        assert_eq!(
            parse_cli_args(["set-profile", "balanced"]).unwrap(),
            CliCommand::SetProfile {
                profile: PerformanceProfile::Balanced
            }
        );
        assert_eq!(
            parse_cli_args(["set-profile", "performance"]).unwrap(),
            CliCommand::SetProfile {
                profile: PerformanceProfile::Performance
            }
        );
        assert_eq!(
            parse_cli_args(["set-profile", "custom"]).unwrap(),
            CliCommand::SetProfile {
                profile: PerformanceProfile::Custom
            }
        );
        assert_eq!(
            parse_cli_args(["apply-layout", "Work Desk"]).unwrap(),
            CliCommand::ApplyLayout {
                target: "Work Desk".into()
            }
        );

        let id = WallpaperId::new();
        let id_str = id.to_string();
        assert_eq!(
            parse_cli_args(["set-wallpaper", id_str.as_str()]).unwrap(),
            CliCommand::SetWallpaper {
                wallpaper_id: id,
                monitor: None
            }
        );
        assert_eq!(
            parse_cli_args(["set-wallpaper", id_str.as_str(), "DISPLAY1"]).unwrap(),
            CliCommand::SetWallpaper {
                wallpaper_id: id,
                monitor: Some("DISPLAY1".into())
            }
        );
        assert_eq!(
            parse_cli_args(["export-diagnostics", r"C:\Temp\diag.zip"]).unwrap(),
            CliCommand::ExportDiagnostics {
                output_path: r"C:\Temp\diag.zip".into()
            }
        );
        assert_eq!(parse_cli_args(["--help"]).unwrap(), CliCommand::Help);
    }

    #[test]
    fn rejects_invalid_inputs() {
        assert!(parse_cli_args::<[&str; 0], &str>([]).is_err());
        assert!(parse_cli_args(["unknown-cmd"]).is_err());
        assert!(parse_cli_args(["status", "extra"]).is_err());
        assert!(parse_cli_args(["next", "extra"]).is_err());
        assert!(parse_cli_args(["pause", "a", "b"]).is_err());
        assert!(parse_cli_args(["mute"]).is_err());
        assert!(parse_cli_args(["mute", "maybe"]).is_err());
        assert!(parse_cli_args(["set-profile"]).is_err());
        assert!(parse_cli_args(["set-profile", "turbo"]).is_err());
        assert!(parse_cli_args(["apply-layout"]).is_err());
        assert!(parse_cli_args(["apply-layout", ""]).is_err());
        assert!(parse_cli_args(["set-wallpaper"]).is_err());
        assert!(parse_cli_args(["set-wallpaper", "not-a-uuid"]).is_err());
        assert!(parse_cli_args(["export-diagnostics"]).is_err());
        assert!(parse_cli_args(["export-diagnostics", "a.zip", "b.zip"]).is_err());
    }
}
