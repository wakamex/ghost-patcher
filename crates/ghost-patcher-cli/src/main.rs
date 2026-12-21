mod disclaimer;
mod http;
mod manifest;
mod win_attach;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::manifest::{
    resolve_selected_fixes, verify_game_dir_matches, verify_manifest_safety, verify_overlay_bytes,
    PatchManifest, DEFAULT_MANIFEST_URL,
};

#[derive(Parser)]
#[command(
    name = "ghost-patcher",
    version,
    about = "Memory-only CPython 3.12 runtime bug-fix loader for Fenris QA/developers (BREAKS EULA if used on live servers)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Fetch and verify a release manifest (and optional local game directory) without touching any process
    VerifyManifest {
        /// Manifest file path or immutable GitHub Release HTTPS URL
        #[arg(long, default_value = DEFAULT_MANIFEST_URL)]
        manifest: String,
        /// Optional game directory containing start.ini and code.ccp to check against the build gate
        #[arg(long)]
        game_dir: Option<PathBuf>,
    },
    /// Apply selected verified performance/bug fixes in memory to a running client process
    Apply {
        /// Manifest file path or immutable GitHub Release HTTPS URL
        #[arg(long, default_value = DEFAULT_MANIFEST_URL)]
        manifest: String,
        /// Explicit target PID (defaults to locating a single running exefile.exe)
        #[arg(long)]
        pid: Option<u32>,
        /// Process name to look up when --pid is omitted
        #[arg(long, default_value = "exefile.exe")]
        process: String,
        /// Override game directory containing start.ini and code.ccp (inferred from target exe by default)
        #[arg(long)]
        game_dir: Option<PathBuf>,
        /// Comma-separated list of fix IDs to apply (prompts interactively per fix if omitted)
        #[arg(long, value_delimiter = ',')]
        fixes: Vec<String>,
        /// Select all non-disabled fixes from the manifest
        #[arg(long)]
        all: bool,
        /// Verify manifest, hashes, build gate, and anti-cheat check without attaching to the process
        #[arg(long)]
        dry_run: bool,
        /// Skip build/code.ccp hash gate ONLY for offline synthetic Python test harnesses
        #[arg(long)]
        allow_unverified_offline_harness: bool,
        /// Path to ghost_patcher_hook.dll (defaults to sibling of ghost-patcher.exe)
        #[arg(long)]
        hook_dll: Option<PathBuf>,
        /// Acknowledge the Fenris-only EULA disclaimer non-interactively
        #[arg(long)]
        accept_eula_risk: bool,
    },
    /// Query which ghost-patcher fixes are currently active in memory inside a target process
    Status {
        #[arg(long)]
        pid: Option<u32>,
        #[arg(long, default_value = "exefile.exe")]
        process: String,
        #[arg(long)]
        hook_dll: Option<PathBuf>,
        #[arg(long)]
        accept_eula_risk: bool,
    },
    /// Cleanly revert applied fixes in memory and restore the original Python methods
    Revert {
        #[arg(long)]
        pid: Option<u32>,
        #[arg(long, default_value = "exefile.exe")]
        process: String,
        /// Specific comma-separated fix IDs to revert (reverts all active fixes if omitted)
        #[arg(long, value_delimiter = ',')]
        fixes: Vec<String>,
        #[arg(long)]
        hook_dll: Option<PathBuf>,
        #[arg(long)]
        accept_eula_risk: bool,
    },
}

fn default_hook_dll() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("cannot resolve current executable path")?;
    let dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("executable has no parent directory"))?;
    Ok(dir.join("ghost_patcher_hook.dll"))
}

fn temp_result_path(pid: u32) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ghost-patcher-{pid}-{nanos}.result.json"))
}

fn load_and_verify_manifest(source: &str) -> Result<(PatchManifest, String)> {
    let raw = http::fetch_bytes(source, None)
        .with_context(|| format!("failed loading manifest from {source}"))?;
    let manifest: PatchManifest =
        serde_json::from_slice(&raw).context("failed parsing manifest.json")?;
    verify_manifest_safety(&manifest)?;

    let overlay_bytes = http::fetch_bytes(&manifest.overlay_script_url, Some(source))
        .with_context(|| {
            format!(
                "failed loading overlay script from {}",
                manifest.overlay_script_url
            )
        })?;
    let overlay_source = verify_overlay_bytes(&overlay_bytes, &manifest)?;
    Ok((manifest, overlay_source))
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::VerifyManifest { manifest, game_dir } => {
            disclaimer::print_banner();
            let (m, _src) = load_and_verify_manifest(&manifest)?;
            println!("Manifest verified OK:");
            println!("  release_tag      : {}", m.release_tag);
            println!("  target_build     : {}", m.target_build);
            println!("  code_ccp_sha256  : {}", m.code_ccp_sha256);
            println!("  overlay_sha256   : {}", m.overlay_script_sha256);
            println!("  available fixes  : {}", m.fixes.len());
            for f in &m.fixes {
                println!(
                    "    - {} [{}]: {} ({})",
                    f.id,
                    if f.disabled { "DISABLED" } else { "enabled" },
                    f.title,
                    f.impact
                );
            }
            if let Some(dir) = game_dir {
                verify_game_dir_matches(&dir, &m)?;
                println!("  local build gate : MATCHED ({})", dir.display());
            }
            Ok(())
        }
        Command::Apply {
            manifest,
            pid,
            process,
            game_dir,
            fixes,
            all,
            dry_run,
            allow_unverified_offline_harness,
            hook_dll,
            accept_eula_risk,
        } => {
            disclaimer::require_eula_signoff(accept_eula_risk)?;
            let (m, overlay_source) = load_and_verify_manifest(&manifest)?;

            let selected = if all {
                m.fixes
                    .iter()
                    .filter(|f| !f.disabled)
                    .map(|f| f.id.clone())
                    .collect::<Vec<_>>()
            } else if !fixes.is_empty() {
                resolve_selected_fixes(&m, &fixes)?
            } else {
                disclaimer::select_fixes_interactively(&m.fixes)?
            };

            if selected.is_empty() {
                println!("No fixes selected; nothing done.");
                return Ok(());
            }

            let (target_pid, exe_path) = win_attach::find_target_pid(pid, &process)?;
            let resolved_game_dir = game_dir
                .or_else(|| win_attach::infer_game_dir_from_exe(&exe_path));

            win_attach::check_no_anticheat(target_pid, resolved_game_dir.as_deref())?;

            if allow_unverified_offline_harness {
                eprintln!("[gate] --allow-unverified-offline-harness set; skipping start.ini/code.ccp build hash gate.");
            } else {
                let Some(dir) = resolved_game_dir.as_ref() else {
                    bail!(
                        "Could not locate start.ini and code.ccp next to {}. Pass --game-dir DIR.",
                        exe_path.display()
                    );
                };
                verify_game_dir_matches(dir, &m)?;
                println!(
                    "[gate] Verified build {} and code.ccp SHA-256 in {}",
                    m.target_build,
                    dir.display()
                );
            }

            if dry_run {
                println!(
                    "[dry-run] All safety gates passed for PID {target_pid} ({}). Would apply: {:?}",
                    exe_path.display(),
                    selected
                );
                return Ok(());
            }

            let dll = match hook_dll {
                Some(p) => p,
                None => default_hook_dll()?,
            };
            let result_path = temp_result_path(target_pid);
            let runner = win_attach::build_apply_runner(&overlay_source, &selected, &result_path)?;
            let res = win_attach::execute_in_target(target_pid, &dll, &runner, &result_path)?;
            println!("{}", serde_json::to_string_pretty(&res)?);
            if !res.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                bail!("Overlay reported failure (see JSON output above).");
            }
            Ok(())
        }
        Command::Status {
            pid,
            process,
            hook_dll,
            accept_eula_risk,
        } => {
            disclaimer::require_eula_signoff(accept_eula_risk)?;
            let (target_pid, exe_path) = win_attach::find_target_pid(pid, &process)?;
            win_attach::check_no_anticheat(
                target_pid,
                win_attach::infer_game_dir_from_exe(&exe_path).as_deref(),
            )?;
            let dll = match hook_dll {
                Some(p) => p,
                None => default_hook_dll()?,
            };
            let result_path = temp_result_path(target_pid);
            let runner = win_attach::build_status_runner(&result_path)?;
            let res = win_attach::execute_in_target(target_pid, &dll, &runner, &result_path)?;
            println!("{}", serde_json::to_string_pretty(&res)?);
            Ok(())
        }
        Command::Revert {
            pid,
            process,
            fixes,
            hook_dll,
            accept_eula_risk,
        } => {
            disclaimer::require_eula_signoff(accept_eula_risk)?;
            let (target_pid, exe_path) = win_attach::find_target_pid(pid, &process)?;
            win_attach::check_no_anticheat(
                target_pid,
                win_attach::infer_game_dir_from_exe(&exe_path).as_deref(),
            )?;
            let dll = match hook_dll {
                Some(p) => p,
                None => default_hook_dll()?,
            };
            let result_path = temp_result_path(target_pid);
            let wanted = if fixes.is_empty() {
                None
            } else {
                Some(fixes.as_slice())
            };
            let runner = win_attach::build_revert_runner(wanted, &result_path)?;
            let res = win_attach::execute_in_target(target_pid, &dll, &runner, &result_path)?;
            println!("{}", serde_json::to_string_pretty(&res)?);
            if !res.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                bail!("Revert reported errors (see JSON output above).");
            }
            Ok(())
        }
    }
}
