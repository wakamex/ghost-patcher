use anyhow::{bail, Result};
use std::io::{self, Write};

use crate::manifest::FixEntry;

pub const BANNER: &str = r#"
*******************************************************************************
!!!   DO NOT RUN THIS UNLESS YOU WORK FOR FENRIS - IT BREAKS THE EULA!!!    !!!
*******************************************************************************
!!!  WARNING: Modifying a running online game client violates the EULA.     !!!
!!!  Your account CAN BE PERMANENTLY BANNED.                                !!!
!!!                                                                         !!!
!!!  This tool exists ONLY as a transparent, memory-only QA/reproducer      !!!
!!!  harness for Fenris engineers to A/B test client performance fixes      !!!
!!!  live without rebuilding code.ccp.                                      !!!
!!!                                                                         !!!
!!!  - Memory-only: modifies zero game files on disk.                       !!!
!!!  - Zero game code redistributed: fetches auditable Python overlays      !!!
!!!    from an immutable tagged GitHub Release after SHA-256 verification.  !!!
!!!  - Zero anti-cheat evasion: refuses to run if anti-cheat is detected.   !!!
!!!  - Performance and bug fixes only: zero automation or gameplay edge.    !!!
!!!  - Provided AS IS with ZERO warranty or liability. See LEGAL.md.        !!!
*******************************************************************************
"#;

pub const ACCEPT_PHRASE: &str = "I WORK FOR FENRIS OR ACCEPT EULA BAN RISK";

pub fn print_banner() {
    eprintln!("{BANNER}");
}

pub fn require_eula_signoff(preaccepted: bool) -> Result<()> {
    print_banner();
    if preaccepted {
        eprintln!("[disclaimer] --accept-eula-risk passed; proceeding under explicit user risk.");
        return Ok(());
    }
    eprint!("Type exact phrase to continue [{ACCEPT_PHRASE}]: ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    if line.trim() != ACCEPT_PHRASE {
        bail!("Aborted: EULA risk confirmation phrase did not match.");
    }
    Ok(())
}

pub fn select_fixes_interactively(fixes: &[FixEntry]) -> Result<Vec<String>> {
    let mut chosen = Vec::new();
    eprintln!("\nSelect which performance/bug fixes to apply in memory (each is revertable):\n");
    for fix in fixes {
        if fix.disabled {
            eprintln!("  [DISABLED] {} - {} (skipped by manifest kill-switch)", fix.id, fix.title);
            continue;
        }
        eprintln!("  Fix ID : {}", fix.id);
        eprintln!("  Title  : {}", fix.title);
        eprintln!("  Target : {}", fix.target_symbol);
        eprintln!("  Impact : {}", fix.impact);
        eprintln!("  Summary: {}", fix.summary);
        eprint!("  Apply {}? [y/N]: ", fix.id);
        io::stderr().flush()?;
        let mut ans = String::new();
        io::stdin().read_line(&mut ans)?;
        let a = ans.trim().to_ascii_lowercase();
        if a == "y" || a == "yes" {
            chosen.push(fix.id.clone());
        }
        eprintln!();
    }
    Ok(chosen)
}
