use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/wakamex/ghost-bug/releases/download/v0.2.2/manifest.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchManifest {
    pub schema_version: u32,
    pub release_tag: String,
    pub target_build: u64,
    pub code_ccp_sha256: String,
    #[serde(default)]
    pub kill_switch: bool,
    #[serde(default)]
    pub kill_switch_reason: Option<String>,
    pub overlay_script_url: String,
    pub overlay_script_sha256: String,
    pub fixes: Vec<FixEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixEntry {
    pub id: String,
    pub title: String,
    pub target_symbol: String,
    pub impact: String,
    pub summary: String,
    #[serde(default = "default_true")]
    pub revertable: bool,
    #[serde(default)]
    pub disabled: bool,
}

fn default_true() -> bool {
    true
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("failed reading {}", path.display()))?;
    Ok(sha256_hex(&bytes))
}

pub fn parse_start_ini_build(contents: &str) -> Result<u64> {
    for raw in contents.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[')
        {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("build") {
                return v
                    .trim()
                    .parse::<u64>()
                    .with_context(|| format!("invalid build number in start.ini: {v}"));
            }
        }
    }
    Err(anyhow!("no 'build = ...' entry found in start.ini"))
}

pub fn verify_game_dir_matches(game_dir: &Path, manifest: &PatchManifest) -> Result<()> {
    let start_ini = game_dir.join("start.ini");
    let code_ccp = game_dir.join("code.ccp");

    let ini_text = fs::read_to_string(&start_ini)
        .with_context(|| format!("missing or unreadable {}", start_ini.display()))?;
    let found_build = parse_start_ini_build(&ini_text)?;
    if found_build != manifest.target_build {
        bail!(
            "Build gate mismatch: {} reports build {}, but manifest targets build {}. Refusing to patch.",
            start_ini.display(),
            found_build,
            manifest.target_build
        );
    }

    let found_hash = sha256_file(&code_ccp)?;
    if !found_hash.eq_ignore_ascii_case(&manifest.code_ccp_sha256) {
        bail!(
            "code.ccp SHA-256 mismatch: found {}, expected {}. Refusing to patch a different client build.",
            found_hash,
            manifest.code_ccp_sha256
        );
    }
    Ok(())
}

pub fn verify_manifest_safety(manifest: &PatchManifest) -> Result<()> {
    if manifest.schema_version != 1 {
        bail!("Unsupported manifest schema_version {}", manifest.schema_version);
    }
    if manifest.kill_switch {
        let reason = manifest
            .kill_switch_reason
            .as_deref()
            .unwrap_or("disabled by manifest maintainer");
        bail!("Manifest kill-switch is active: {reason}");
    }
    if manifest.code_ccp_sha256.len() != 64 {
        bail!("Invalid code_ccp_sha256 in manifest");
    }
    if manifest.overlay_script_sha256.len() != 64 {
        bail!("Invalid overlay_script_sha256 in manifest");
    }
    Ok(())
}

pub fn verify_overlay_bytes(bytes: &[u8], manifest: &PatchManifest) -> Result<String> {
    let actual = sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(&manifest.overlay_script_sha256) {
        bail!(
            "Overlay script SHA-256 mismatch! Downloaded {}, manifest expects {}. Refusing to execute.",
            actual,
            manifest.overlay_script_sha256
        );
    }
    String::from_utf8(bytes.to_vec()).context("overlay script is not valid UTF-8")
}

pub fn resolve_selected_fixes(
    manifest: &PatchManifest,
    requested: &[String],
) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for id in requested {
        let Some(entry) = manifest.fixes.iter().find(|f| f.id == *id) else {
            bail!("Unknown fix id '{id}' in manifest {}", manifest.release_tag);
        };
        if entry.disabled {
            bail!("Fix '{id}' is disabled by manifest kill-switch");
        }
        if !out.contains(&entry.id) {
            out.push(entry.id.clone());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> PatchManifest {
        let script = b"def apply_fixes(ids):\n    return {'applied': ids}\n";
        PatchManifest {
            schema_version: 1,
            release_tag: "v0.1.0".to_string(),
            target_build: 3869583,
            code_ccp_sha256: sha256_hex(b"dummy-code-ccp"),
            kill_switch: false,
            kill_switch_reason: None,
            overlay_script_url: "apply_fixes.py".to_string(),
            overlay_script_sha256: sha256_hex(script),
            fixes: vec![
                FixEntry {
                    id: "fix1_container_inplace".to_string(),
                    title: "In-place container update".to_string(),
                    target_symbol: "_InvContBase.OnVariantDetailsChanged".to_string(),
                    impact: "28x-266x faster per stack change".to_string(),
                    summary: "Update matching rows in place instead of full rebuild".to_string(),
                    revertable: true,
                    disabled: false,
                },
                FixEntry {
                    id: "fix_disabled".to_string(),
                    title: "Disabled test fix".to_string(),
                    target_symbol: "noop".to_string(),
                    impact: "none".to_string(),
                    summary: "disabled".to_string(),
                    revertable: true,
                    disabled: true,
                },
            ],
        }
    }

    #[test]
    fn parses_start_ini_build() {
        let ini = "[main]\nversion = 20.04\nbuild = 3869583\ncodename = cycle-8\n";
        assert_eq!(parse_start_ini_build(ini).unwrap(), 3869583);
    }

    #[test]
    fn rejects_mismatched_overlay_hash() {
        let m = sample_manifest();
        assert!(verify_overlay_bytes(b"tampered", &m).is_err());
    }

    #[test]
    fn respects_kill_switch_and_disabled_fix() {
        let mut m = sample_manifest();
        assert!(resolve_selected_fixes(&m, &["fix_disabled".into()]).is_err());
        assert_eq!(
            resolve_selected_fixes(&m, &["fix1_container_inplace".into()]).unwrap(),
            vec!["fix1_container_inplace"]
        );
        m.kill_switch = true;
        assert!(verify_manifest_safety(&m).is_err());
    }

    #[test]
    fn verifies_build_and_code_ccp_hash() {
        let m = sample_manifest();
        let tmp = std::env::temp_dir().join(format!(
            "ghost_patcher_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("start.ini"), "[main]\nbuild = 3869583\n").unwrap();
        fs::write(tmp.join("code.ccp"), b"dummy-code-ccp").unwrap();
        verify_game_dir_matches(&tmp, &m).unwrap();

        fs::write(tmp.join("code.ccp"), b"different-build").unwrap();
        assert!(verify_game_dir_matches(&tmp, &m).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }
}
